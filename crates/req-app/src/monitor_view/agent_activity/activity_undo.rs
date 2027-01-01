//! Taking back what an agent did, with the change journals that exist anyway: a chat turn with "Undo this turn" of
//! the open conversation, a write of an MCP agent with the journal of this run of the app. Both live in
//! memory, so older rows offer nothing. Only in the project of the row, and only while that is open.

use super::ActivityView;
use crate::mcp_runtime::McpRuntime;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::agent_activity_log::ActivityRow;
use req_core::workspace_store::Workspace;
use std::sync::PoisonError;

pub(super) fn workspace_of(row: &ActivityRow, cx: &App) -> Option<Workspace> {
    crate::open_projects::find(row.project.as_ref()?, cx).map(|one| one.workspace)
}

impl ActivityView {
    pub(super) fn can_undo(&self, row: &ActivityRow, cx: &App) -> bool {
        let (Some(journal), Some(turn)) = (row.journal.as_deref(), row.turn) else { return false };
        if workspace_of(row, cx).is_none() {
            return false;
        }
        if row.caller == "chat" {
            let chat = self.chat.as_ref().and_then(|chat| chat.upgrade());
            return chat.is_some_and(|chat| chat.read(cx).project_key() == row.project && chat.read(cx).can_undo_turn_of(journal, turn, cx));
        }
        let kept = cx.global::<McpRuntime>().journal.lock().unwrap_or_else(PoisonError::into_inner);
        kept.id() == journal && kept.can_undo(turn)
    }

    pub(super) fn undo(&mut self, row: &ActivityRow, cx: &mut Context<Self>) {
        // It may have been undone in the chat meanwhile.
        let (true, Some(turn), Some(ws)) = (self.can_undo(row, cx), row.turn, workspace_of(row, cx)) else { return };
        if row.caller == "chat" {
            if let Some(chat) = self.chat.as_ref().and_then(|chat| chat.upgrade()) {
                chat.update(cx, |chat, cx| chat.undo_turn(turn, cx));
                ui_toast::show(Toast::success("Turn undone; the chat says what was taken back."), cx);
            }
        } else {
            let report = cx.global::<McpRuntime>().journal.lock().unwrap_or_else(PoisonError::into_inner).undo_turn(turn, &ws);
            let toast = match report.skipped.first() {
                Some(reason) => Toast::error(format!("Not undone: {reason}")),
                None => Toast::success("Change undone."),
            };
            ui_toast::show(toast, cx);
        }
        cx.notify();
    }
}
