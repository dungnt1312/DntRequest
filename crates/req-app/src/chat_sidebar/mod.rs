//! AI chat sidebar (right panel, Ctrl+L): free questions to the owner's own OpenAI-compatible
//! model, run as an agent over the app's tools (`chat_tool_runner`): list / read / write / send
//! requests, environments, plus the tools of the connected MCP servers. One turn runs on the
//! background executor (`chat_turn_runner`); text and tool cards stream in (`chat_turn_events`);
//! "Stop" cancels it. Writes are journalled: reviewed, applied or undone in `chat_review_actions`.

mod chat_attachments;
mod chat_composer;
mod chat_conversation;
mod chat_entry_render;
mod chat_history_persist;
mod chat_library_views;
mod chat_mentions;
mod chat_panel_render;
mod chat_project;
mod chat_project_bar;
mod chat_quick_actions;
mod chat_review_actions;
mod chat_settings_form;
mod chat_tool_card;
mod chat_tool_runner;
mod chat_turn_events;
mod chat_turn_runner;

pub use chat_panel_render::{CloseChat, NeedsAttention, OpenAiSettings};
pub use chat_quick_actions::QuickAction;
pub(crate) use chat_tool_card::ToolCard;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use req_core::chat_history_store::ConversationInfo;
use req_core::chat_preferences::ChatPreferences;
use req_core::llm_provider_settings::{LlmSettings, load_llm_settings};

/// One attached screenshot: preview image + what is sent to the model.
pub(crate) struct Attachment {
    pub preview: Arc<Image>,
    pub data_url: String,
}

/// What the panel shows (the wire-format messages live in `ChatConversation::history`).
pub(crate) enum ChatEntry {
    User { text: String, images: Vec<Arc<Image>>, chips: Vec<String> },
    /// A note ("Stopped", what an undo did).
    Step(String),
    /// Markdown answer, growing while it streams.
    Assistant { raw: String },
    Tool(Box<ToolCard>),
    /// End of a turn: token usage and "Undo this turn".
    TurnEnd { turn: u64, prompt: u64, completion: u64 },
    Error(String),
}

/// What the panel body shows.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PanelView {
    Chat,
    /// Saved conversations.
    History,
}

pub struct ChatSidebar {
    pub(crate) llm: LlmSettings,
    pub(crate) conversation: chat_conversation::ChatConversation,
    /// A turn is running (input stays editable; sending waits).
    pub(crate) busy: bool,
    /// Cancel flag of the running turn ("Stop", new conversation).
    cancel: Option<Arc<AtomicBool>>,
    pub(crate) view: PanelView,
    /// Lists shown by the History view (reloaded when the view opens).
    pub(crate) saved_chats: Vec<ConversationInfo>,
    pub(crate) history_search: Entity<InputState>,
    pub(crate) rename_input: Entity<InputState>,
    /// Saved conversation being renamed.
    pub(crate) renaming: Option<String>,
    pub(crate) input: Entity<TextareaState>,
    pub(crate) scroll: ScrollHandle,
    /// Where a turn finds its project, environment and open request (`chat_project`).
    panels: chat_project::ChatPanels,
    /// Projects that were open while the composer held something.
    typed_in: req_core::chat_composer_projects::ComposerProjects,
    /// "shop · dev" of the running turn.
    turn_place: Option<String>,
    /// A delete the running turn is waiting on: (the question, the answer goes here).
    pub(crate) pending_delete: Option<(req_core::mcp_action_question::ActionQuestion, std::sync::mpsc::Sender<bool>)>,
    /// Number of the latest turn (journal entries are grouped by it).
    turn: u64,
    pub(crate) preferences: ChatPreferences,
    pub(crate) picker: Option<chat_mentions::MentionPicker>,
    _subscriptions: [Subscription; 3],
}

impl ChatSidebar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let llm = load_llm_settings();
        crate::ai_ready_gate::set_ai_ready(llm.is_configured(), cx);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .submit_on_enter(true)
                .placeholder("Ask AI to create, edit or run requests…")
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            // With the mention list open, Enter takes its first match.
            InputEvent::PressEnter { shift: false, .. } => {
                if !this.pick_first_mention(window, cx) {
                    this.send(window, cx);
                }
            }
            InputEvent::Change => {
                this.note_composer_projects(cx);
                this.follow_mention_query(cx);
            }
            _ => {}
        });
        let history_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats"));
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let search_changes = cx.subscribe_in(&history_search, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_history(cx);
            }
        });
        let rename_enter = cx.subscribe_in(&rename_input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.finish_rename(cx);
            }
        });
        Self {
            llm,
            conversation: Default::default(),
            busy: false,
            cancel: None,
            view: PanelView::Chat,
            saved_chats: Vec::new(),
            history_search,
            rename_input,
            renaming: None,
            input,
            scroll: ScrollHandle::new(),
            panels: Default::default(),
            typed_in: Default::default(),
            turn_place: None,
            pending_delete: None,
            turn: 0,
            preferences: ChatPreferences::load(),
            picker: None,
            _subscriptions: [subscription, search_changes, rename_enter],
        }
    }

    /// Puts `text` in the input (example questions) and focuses it.
    pub fn draft_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.view = PanelView::Chat;
        self.input.update(cx, |state, cx| {
            state.set_value(text.to_string(), window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// The owner's answer to "Delete <path>?"; the waiting turn continues.
    pub(crate) fn answer_delete(&mut self, yes: bool, cx: &mut Context<Self>) {
        if let Some((_, reply)) = self.pending_delete.take() {
            let _ = reply.send(yes);
        }
        cx.notify();
    }

    pub fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Whether the newest content is in view: streaming only follows then.
    fn at_bottom(&self) -> bool {
        self.scroll.max_offset().y + self.scroll.offset().y < px(48.)
    }

    fn scroll_to_bottom(&self) {
        self.scroll.scroll_to_bottom();
    }
}
