//! Chat history on disk (`req_core::chat_history_store`): the current conversation is saved after
//! every turn; the History view lists saved ones, opens (continues) or deletes them. Small JSON files, read/written on the UI thread.

use super::{ChatEntry, ChatSidebar, PanelView, ToolCard};
use req_core::chat_history_library::search_conversations;
use req_core::chat_write_session::forget_staged;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::chat_history_store::{Conversation, StoredEntry, delete_conversation, load_conversation, masked_for_disk, save_conversation};
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::app_paths::now_ms;
use req_core::error_log::note_error;

impl ChatSidebar {
    /// Saves the current conversation (creating its file on the first save).
    pub(super) fn persist(&mut self) {
        if self.conversation.entries.is_empty() {
            return;
        }
        // The file is plain text: without the secrets to hide in it, nothing is written.
        let workspace = self.conversation.workspace();
        let secrets = match workspace.map(workspace_secrets).transpose() {
            Ok(secrets) => secrets.unwrap_or_default(),
            Err(err) => {
                note_error("the chat was not saved: its secrets cannot be read", err.as_ref());
                return;
            }
        };
        let entries = self
            .conversation
            .entries
            .iter()
            .map(|e| match e {
                ChatEntry::User { text, images, chips } => {
                    let attached: String = chips.iter().map(|c| format!("\n[{c}]")).collect();
                    StoredEntry::User { text: format!("{text}{attached}"), images: images.len() }
                }
                ChatEntry::Step(s) => StoredEntry::Step(s.clone()),
                ChatEntry::Assistant { raw } => StoredEntry::Assistant(raw.clone()),
                ChatEntry::Error(s) => StoredEntry::Error(s.clone()),
                ChatEntry::TurnEnd { prompt, completion, .. } => StoredEntry::Usage { prompt: *prompt, completion: *completion },
                ChatEntry::Tool(card) => StoredEntry::Tool {
                    label: card.label.clone(),
                    target: card.target.clone(),
                    status: card.status(self.card_state(card)),
                    diff: card.saved_rows(),
                },
            })
            .collect();
        let id = self.conversation.file_id.get_or_insert_with(|| now_ms().to_string()).clone();
        let conversation = Conversation { id, title: "Chat".into(), custom_title: None, project: self.project_key(), updated_ms: now_ms(), messages: self.conversation.history.clone(), entries };
        if let Err(err) = save_conversation(&masked_for_disk(conversation, &secrets)) {
            note_error("the chat was not saved", err.as_ref());
        }
    }

    /// Opens a saved conversation in place of the current one (a running turn is stopped), in its own project.
    pub(crate) fn open_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(saved) = load_conversation(id) else {
            self.saved_chats = search_conversations(&self.history_search.read(cx).value());
            cx.notify();
            return;
        };
        let workspace = match self.project_of_saved(saved.project.as_ref(), cx) {
            Ok(workspace) => workspace,
            Err(project) => return ui_toast::show(Toast::error(format!("Open project {project} to open this chat")), cx),
        };
        self.new_conversation(cx);
        self.conversation.reopen(workspace);
        self.tell_panels(cx);
        self.conversation.entries = saved
            .entries
            .into_iter()
            .map(|e| match e {
                StoredEntry::User { text, images } if images > 0 => ChatEntry::User { text: format!("{text}\n[{images} image(s)]").trim().to_string(), images: Vec::new(), chips: Vec::new() },
                StoredEntry::User { text, .. } => ChatEntry::User { text, images: Vec::new(), chips: Vec::new() },
                StoredEntry::Step(s) => ChatEntry::Step(s),
                StoredEntry::Assistant(raw) => ChatEntry::Assistant { raw },
                StoredEntry::Error(s) => ChatEntry::Error(s),
                // Loaded chats have no journal, so turn 0: nothing to undo.
                StoredEntry::Usage { prompt, completion } => ChatEntry::TurnEnd { turn: 0, prompt, completion },
                StoredEntry::Tool { label, target, status, diff } => {
                    let status = if status == "waiting for review" { "not applied".into() } else { status };
                    ChatEntry::Tool(Box::new(ToolCard::saved(label, target, status, diff)))
                }
            })
            .collect();
        self.conversation.history = saved.messages;
        // The journal of a saved chat is gone: what was still waiting can never be applied.
        forget_staged(&mut self.conversation.history);
        self.conversation.file_id = Some(saved.id);
        self.view = PanelView::Chat;
        self.scroll_to_bottom();
        cx.notify();
    }

    pub(crate) fn delete_saved_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        delete_conversation(id);
        if self.conversation.file_id.as_deref() == Some(id) {
            self.conversation.file_id = None;
        }
        self.saved_chats = search_conversations(&self.history_search.read(cx).value());
        cx.notify();
    }

    /// Header buttons: open a view, or go back to the chat when it is already open.
    pub(crate) fn toggle_view(&mut self, view: PanelView, cx: &mut Context<Self>) {
        self.view = if self.view == view { PanelView::Chat } else { view };
        match self.view {
            PanelView::History => self.saved_chats = search_conversations(&self.history_search.read(cx).value()),
            PanelView::Chat => {}
        }
        cx.notify();
    }
}
