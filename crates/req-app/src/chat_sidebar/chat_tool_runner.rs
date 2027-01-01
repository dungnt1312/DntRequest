//! What the chat agent can do in one turn: the system prompt and the tools = the app's own tool
//! registry (requests, collections, environments, sending), run through the write session (journal
//! and review), plus the tools of the connected MCP servers. Built per turn on the UI thread, used
//! on the background thread by `run_chat_turn`.

use anyhow::Result;
use req_core::api_tool_registry::default_registry;
use req_core::chat_composer_projects::secrets_of_projects;
use req_core::chat_outbound_redaction::redact_messages;
use req_core::chat_prompt_notes::open_request_note;
use req_core::chat_write_session::ChatWriteSession;
use req_core::llm_chat_agent_loop::ToolRunner;
use req_core::mcp_action_question::ConfirmAction;
use req_core::mcp_client_hub::McpHub;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::Arc;

const BASE_PROMPT: &str = "You are the assistant inside DntRequest, a desktop HTTP client (like Postman). The user's collections are folders of request files; \
you read, create, edit, organise and send them with the tools, and you can write a whole collection from an API description, OpenAPI text or cURL commands.\n\
Rules:\n\
- Answer in the language the user writes in. Be brief; use markdown.\n\
- Paths are relative `collection/folder/request name`, no extension. Call list_items before guessing a path.\n\
- Put hosts, tokens and other per-environment values in environment variables and reference them as {{name}}; never hard-code a secret in a request. You never see secret values.\n\
- What a whole collection or folder shares (auth, base URL, headers, plain variables) goes into save_folder_settings once; requests inherit it: new ones take the parent's auth, a URL starting with \"/\" is appended to the base URL.\n\
- After creating or changing requests, say which paths changed. Send a request when it serves the task; the app itself asks the user where a confirmation is needed.\n\
- Pass values from one answer to the next request with \"captures\" and check answers with \"assertions\", both saved with save_request. A captured value is kept as a secret that you never see: use it as {{name}}.\n\
- To test a whole folder, call run_collection once instead of sending its requests one by one; read_run_report gives the result of an earlier run.\n\
- Write a whole API with one save_requests call and import the text of a file with import_collection, not one request at a time. Keep documented answers of a request with save_response_example.\n\
- Deleting asks the user for confirmation in the app; if they refuse, do not retry.\n\
- A tool result's \"review\" field says whether a change is waiting for the user, was applied, discarded or undone; trust it over your own memory.\n\
- When a response body is long, summarise what matters instead of repeating it.\n";

const REVIEW_PROMPT: &str = "Review mode is on: your writes are staged and the user applies or discards them in the app. Say that they are waiting, and do not claim they are saved. Deleting or restoring a saved item is not staged: it takes effect at once.\n";

pub(crate) struct ChatToolRunner {
    /// `None` when the workspace folder could not be opened: only MCP tools are offered.
    pub session: Option<ChatWriteSession>,
    /// Their secrets are hidden in everything that is sent, not only those of the project it works in.
    pub projects: Vec<Workspace>,
    pub hub: Arc<McpHub>,
    /// Asks before a flagged tool of `hub`; "Stop" answers it with "no".
    pub confirm: ConfirmAction,
    /// What the user calls the project all tools work in.
    pub project: String,
    /// Item path of the request shown in the editor.
    pub open_request: Option<String>,
    /// Which environment is selected for the open collection, with variable names, never values.
    pub environment_note: Option<String>,
    pub review: bool,
}

impl ToolRunner for ChatToolRunner {
    fn definitions(&self) -> Value {
        let mut tools = if self.session.is_some() { default_registry().definitions().as_array().cloned().unwrap_or_default() } else { Vec::new() };
        tools.extend(self.hub.definitions());
        Value::Array(tools)
    }

    fn step_label(&self, name: &str, args: &Value) -> String {
        if self.hub.owns(name) {
            return format!("MCP: {}", name.trim_start_matches("mcp__").replace("__", " › "));
        }
        default_registry().label(name, args)
    }

    fn run(&self, name: &str, args: &Value) -> Result<Value> {
        self.run_call("", name, args)
    }

    fn run_call(&self, call_id: &str, name: &str, args: &Value) -> Result<Value> {
        if self.hub.owns(name) {
            let call = |confirm: &ConfirmAction| self.hub.call_asking(name, args, Some(confirm));
            return match &self.session {
                Some(session) => session.run_external(name, args, &self.confirm, call),
                None => call(&self.confirm),
            };
        }
        let session = self.session.as_ref().ok_or_else(|| anyhow::anyhow!("the workspace folder isn't open"))?;
        session.run(call_id, name, args)
    }

    fn redact(&self, body: &mut Value) -> Result<()> {
        redact_messages(body, &secrets_of_projects(&self.projects)?);
        Ok(())
    }

    fn system_prompt(&self) -> String {
        let mut prompt = String::from(BASE_PROMPT);
        if self.review {
            prompt.push_str(REVIEW_PROMPT);
        }
        if self.session.is_some() {
            prompt.push_str(&format!("You work in the project {} only; the user may look at another one meanwhile.\n", json!(self.project)));
            prompt.push_str("Environments belong to a collection. Tools use the one the user has selected for it unless you name another in the \"environment\" argument.\n");
        }
        if let Some(note) = &self.environment_note {
            prompt.push_str(note);
        }
        if let Some(path) = &self.open_request {
            prompt.push_str(&open_request_note(path));
        }
        let servers = self.hub.status();
        if !servers.is_empty() {
            prompt.push_str(&format!("Connected MCP servers: {}. Their tools are named mcp__<server>__<tool>.\n", json!(servers.iter().map(|(n, c)| format!("{n} ({c} tools)")).collect::<Vec<_>>())));
        }
        prompt
    }
}

#[cfg(test)]
mod tests {
    use super::{BASE_PROMPT, ChatToolRunner, REVIEW_PROMPT};
    use req_core::api_tool_registry::{ToolContext, default_registry};
    use req_core::llm_chat_agent_loop::ToolRunner as _;
    use req_core::workspace_store::Workspace;
    use std::sync::Arc;

    #[test]
    fn the_prompt_says_where_the_turn_works() {
        let dir = std::env::temp_dir().join(format!("req-chat-prompt-{}", std::process::id()));
        let workspace = Workspace::open(&dir).unwrap();
        let ctx = ToolContext { workspace: workspace.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: req_core::caller_policy::Caller::Chat, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() };
        let session = req_core::chat_write_session::ChatWriteSession::new(ctx, true, Default::default(), 1);
        let environment_note = Some("Environment selected for collection api: dev.\n".to_string());
        let tools = ChatToolRunner { session: Some(session), projects: vec![workspace], hub: Default::default(), confirm: Arc::new(|_| false), project: "shop".into(), open_request: None, environment_note, review: true };
        let prompt = tools.system_prompt();
        assert!(prompt.contains("the project \"shop\" only") && prompt.contains("collection api: dev") && prompt.contains("unless you name another"), "{prompt}");
        assert!(!prompt.contains("default"), "{prompt}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_prompt_names_only_tools_that_exist() {
        let prompt = format!("{BASE_PROMPT}{REVIEW_PROMPT}");
        let named: Vec<&str> = prompt.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|word| word.contains('_')).collect();
        assert!(named.contains(&"list_items"), "{named:?}");
        for name in named {
            assert!(default_registry().get(name).is_some(), "no tool named {name}");
        }
    }

    #[test]
    fn the_prompt_is_for_any_user() {
        let prompt = format!("{BASE_PROMPT}{REVIEW_PROMPT}").to_lowercase();
        assert!(prompt.contains("answer in the language the user writes in"));
        assert!(!prompt.contains("address the user"));
        for word in ["anh", "chi", "vietnamese", "sir", "madam"] {
            assert!(!prompt.split(|c: char| !c.is_alphanumeric()).any(|w| w == word), "the prompt says {word}");
        }
        assert!(prompt.contains("never hard-code a secret") && prompt.contains("you never see secret values") && prompt.contains("reference them as {{name}}"));
        assert!(prompt.contains("send a request when it serves the task; the app itself asks the user") && !prompt.contains("only when the user asks"));
    }
}
