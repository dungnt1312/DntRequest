//! One conversation of the AI chat: everything that goes to the provider or into its file. Leaving it
//! puts a new value in its place, so nothing of the old one, nor a field added later, can stay behind.

use super::chat_mentions::ContextChip;
use super::{Attachment, ChatEntry};
use req_core::chat_write_session::SharedJournal;
use req_core::llm_chat_protocol::user_message;
use serde_json::Value;
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;

#[derive(Default)]
pub(crate) struct ChatConversation {
    /// Another one for every conversation: work started for an earlier one is dropped when it ends.
    pub number: u64,
    /// The project it is about.
    workspace: Option<Workspace>,
    /// It has a question, so it stays in its project.
    pinned: bool,
    /// File id (`chat_history_store`), set on its first question.
    pub file_id: Option<String>,
    /// OpenAI-format messages of finished turns, sent again with every new question.
    pub history: Vec<Value>,
    pub entries: Vec<ChatEntry>,
    pub attachments: Vec<Attachment>,
    /// `@` mentions and "last response", attached to the next question.
    pub chips: Vec<ContextChip>,
    /// What the turns of this conversation changed.
    pub journal: SharedJournal,
}

impl ChatConversation {
    /// A fresh one takes its place. A turn still winding down keeps writing into the old journal.
    pub fn restart(&mut self) {
        *self = Self { number: self.number + 1, workspace: self.workspace.take(), ..Default::default() };
    }

    pub fn workspace(&self) -> Option<&Workspace> {
        self.workspace.as_ref()
    }

    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// The user looks at `workspace`. A conversation without a question goes there, and starts again when that is
    /// another project, for what was attached is of the old one. True when it did.
    pub fn follow(&mut self, workspace: Option<Workspace>) -> bool {
        let same = self.workspace.as_ref().map(ProjectKey::of) == workspace.as_ref().map(ProjectKey::of);
        if self.pinned || same {
            return false;
        }
        self.restart();
        self.workspace = workspace;
        true
    }

    /// A saved conversation of `workspace` takes its place.
    pub fn reopen(&mut self, workspace: Option<Workspace>) {
        self.restart();
        (self.workspace, self.pinned) = (workspace, true);
    }

    /// Adds a question: `text` as shown, `full` as sent. The attachments go with it.
    pub fn ask(&mut self, text: String, full: &str) {
        self.pinned = true;
        let attachments = std::mem::take(&mut self.attachments);
        let chips = std::mem::take(&mut self.chips).iter().map(ContextChip::label).collect();
        let urls: Vec<String> = attachments.iter().map(|a| a.data_url.clone()).collect();
        self.history.push(user_message(full, &urls));
        self.entries.push(ChatEntry::User { text, images: attachments.into_iter().map(|a| a.preview).collect(), chips });
    }
}

#[cfg(test)]
mod tests {
    use super::super::chat_tool_runner::ChatToolRunner;
    use super::{Attachment, ChatConversation, ChatEntry, ContextChip};
    use req_core::collection_environment_store::CollectionEnvironments;
    use req_core::environment_store::{EnvVar, Environment};
    use req_core::llm_chat_agent_loop::run_chat_turn;
    use req_core::llm_provider_settings::LlmSettings;
    use req_core::workspace_store::Workspace;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    const SECRET: &str = "tok-9f8e7d6c5b4a-long";

    /// The body of the next request as the provider receives it.
    fn provider_body(conversation: &ChatConversation, projects: &[&Workspace]) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base_url = format!("http://127.0.0.1:{}/v1", server.server_addr().to_ip().unwrap().port());
        let provider = std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let mut body = String::new();
            request.as_reader().read_to_string(&mut body).unwrap();
            let answer = serde_json::json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "ok"}}]});
            let json = tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap();
            request.respond(tiny_http::Response::from_string(answer.to_string()).with_header(json)).unwrap();
            body
        });
        let tools = ChatToolRunner { session: None, projects: projects.iter().map(|ws| (*ws).clone()).collect(), hub: Default::default(), confirm: Arc::new(|_| false), open_request: None, environment_note: None, project: "one".into(), review: true };
        let settings = LlmSettings { base_url, model: "m".into(), api_key: String::new() };
        run_chat_turn(&settings, &tools, &conversation.history, &|_| {}, &AtomicBool::new(false)).unwrap();
        provider.join().unwrap()
    }

    /// `one` knows the secret, `two` does not.
    fn workspaces(dir: &Path) -> (Workspace, Workspace) {
        let _ = std::fs::remove_dir_all(dir);
        let open = |name: &str| Workspace::open(dir.join(name)).unwrap().with_data_dir(dir.join("data"));
        let (one, two) = (open("one"), open("two"));
        std::fs::create_dir_all(one.root().join("shop")).unwrap();
        let environment = Environment { name: "dev".into(), variables: vec![EnvVar::new("token", SECRET)], ..Default::default() };
        CollectionEnvironments::open(&one, "shop").unwrap().save(&environment).unwrap();
        (one, two)
    }

    #[test]
    fn nothing_of_one_project_reaches_the_provider_from_another() {
        let dir = std::env::temp_dir().join(format!("req-chat-switch-{}", std::process::id()));
        let (one, two) = workspaces(&dir);
        let mut chat = ChatConversation::default();
        assert!(chat.follow(Some(one.clone())));
        chat.ask("first question".into(), &format!("first question {SECRET}"));
        assert!(provider_body(&chat, &[&one]).contains("first question {{token}}"));
        // What the pin protects from: the other project does not know this secret.
        assert!(provider_body(&chat, &[&two]).contains(SECRET));

        // The user looks at the other project: the conversation stays, with its own secrets hidden.
        let (number, journal) = (chat.number, chat.journal.clone());
        assert!(!chat.follow(Some(two.clone())) && !chat.follow(None));
        assert_eq!((chat.number, chat.workspace().unwrap().root()), (number, one.root()));
        assert!(!provider_body(&chat, &[chat.workspace().unwrap()]).contains(SECRET));

        // A new one goes there, and nothing of the old one with it.
        chat.restart();
        chat.attachments.push(Attachment { preview: Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Jpeg, Vec::new())), data_url: "data:image/jpeg;base64,T0xE".into() });
        chat.chips.push(ContextChip::LastResponse(gpui_kit::WeakEntity::new_invalid()));
        chat.file_id = Some("1".into());
        assert!(chat.follow(Some(two.clone())));
        assert!(chat.number != number && chat.file_id.is_none() && chat.entries.is_empty() && !Arc::ptr_eq(&chat.journal, &journal));

        chat.ask("second question".into(), "second question");
        let body = provider_body(&chat, &[&two]);
        assert!(body.contains("second question"));
        for old in ["first question", SECRET, "{{token}}", "T0xE"] {
            assert!(!body.contains(old), "{old} in {body}");
        }
        assert!(matches!(chat.entries.as_slice(), [ChatEntry::User { chips, images, .. }] if chips.is_empty() && images.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_conversation_keeps_its_project() {
        let dir = std::env::temp_dir().join(format!("req-chat-pin-{}", std::process::id()));
        let (one, two) = workspaces(&dir);
        let mut chat = ChatConversation::default();
        chat.follow(Some(one.clone()));
        chat.ask("a".into(), "a");
        let number = chat.number;
        for looked_at in [Some(two.clone()), None, Some(one.clone())] {
            assert!(!chat.follow(looked_at));
        }
        assert_eq!((chat.history.len(), chat.number, chat.workspace().unwrap().root()), (1, number, one.root()));
        // A saved one belongs to its project before anything is asked.
        chat.reopen(Some(two.clone()));
        assert!(chat.history.is_empty() && !chat.follow(Some(one)) && chat.workspace().unwrap().root() == two.root());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_chat_follows_the_panel_and_keeps_the_text() {
        let dir = std::env::temp_dir().join(format!("req-chat-follow-{}", std::process::id()));
        let (one, two) = workspaces(&dir);
        let mut chat = ChatConversation::default();
        assert!(chat.follow(Some(one.clone())) && !chat.follow(Some(one.clone())), "the same project changes nothing");
        assert!(chat.follow(Some(two.clone())) && !chat.is_pinned());
        assert_eq!(chat.workspace().unwrap().root(), two.root());
        // The text stays in the input, so it is sent without the secrets of where it was typed.
        let typed = format!("why is {SECRET} refused?");
        chat.ask(typed.clone(), &typed);
        // R4-1: in this chat of the other project too, as long as the first is open.
        let body = provider_body(&chat, &[&two, &one]);
        assert!(body.contains("why is {{token}} refused?") && !body.contains(SECRET), "{body}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}