//! The user's decisions on what the AI changed: Apply / Discard per card or for all, "Undo this
//! turn", and the review switch. Each decision is also written into the history the model sees.

use super::{ChatEntry, ChatSidebar};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::chat_change_journal::ChangeJournal;
use req_core::llm_chat_agent_loop::mark_tool_result;
use std::sync::MutexGuard;

const APPLIED: &str = "applied by the user: it is written now";
const DISCARDED: &str = "discarded by the user: this change was NOT written and does not exist";
const UNDONE: &str = "undone by the user: this change was taken back and does not exist any more";

impl ChatSidebar {
    pub(crate) fn journal_lock(&self) -> MutexGuard<'_, ChangeJournal> {
        self.conversation.journal.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell_model(&mut self, call_ids: &[String], review: &str) {
        for id in call_ids {
            mark_tool_result(&mut self.conversation.history, id, review);
        }
    }

    pub(crate) fn apply_change(&mut self, entry: u64, cx: &mut Context<Self>) {
        let Some(ws) = self.open_workspace("apply this change", cx) else { return };
        let applied = self.journal_lock().apply(entry, &ws);
        match applied {
            Ok(ids) => self.tell_model(&ids, APPLIED),
            Err(err) => ui_toast::show(Toast::error(format!("Couldn't apply: {err:#}")), cx),
        }
        self.persist();
        cx.notify();
    }

    pub(crate) fn discard_change(&mut self, entry: u64, cx: &mut Context<Self>) {
        let dropped = self.journal_lock().discard(entry);
        match dropped {
            Ok(ids) => self.tell_model(&ids, DISCARDED),
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
        self.persist();
        cx.notify();
    }

    fn apply_all(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.open_workspace("apply these changes", cx) else { return };
        let (applied, errors) = self.journal_lock().apply_all(&ws);
        self.tell_model(&applied, APPLIED);
        if let Some(first) = errors.first() {
            ui_toast::show(Toast::error(format!("{} change(s) not applied: {first}", errors.len())), cx);
        }
        self.persist();
        cx.notify();
    }

    fn discard_all(&mut self, cx: &mut Context<Self>) {
        let dropped = self.journal_lock().discard_all();
        self.tell_model(&dropped, DISCARDED);
        self.persist();
        cx.notify();
    }

    /// Before the conversation is left: waiting changes can no longer be applied, so say so.
    pub(crate) fn discard_waiting_on_leave(&mut self) {
        let dropped = self.journal_lock().discard_all();
        if !dropped.is_empty() {
            self.tell_model(&dropped, DISCARDED);
            self.persist();
        }
    }

    /// For the activity log: `journal` is the one of this conversation, its project is open and the turn has changes
    /// left to undo.
    pub(crate) fn can_undo_turn_of(&self, journal: &str, turn: u64, cx: &App) -> bool {
        let is_open = self.workspace(cx).is_some();
        let kept = self.journal_lock();
        is_open && !self.busy && kept.id() == journal && kept.can_undo(turn)
    }

    pub(crate) fn undo_turn(&mut self, turn: u64, cx: &mut Context<Self>) {
        let Some(ws) = self.open_workspace("undo this turn", cx) else { return };
        let report = self.journal_lock().undo_turn(turn, &ws);
        self.tell_model(&report.undone, UNDONE);
        self.tell_model(&report.discarded, DISCARDED);
        let mut note = format!("Turn undone: {} change(s) taken back, {} dropped", report.undone.len(), report.discarded.len());
        if !report.skipped.is_empty() {
            note.push_str(&format!(". Left as they are: {}", report.skipped.join("; ")));
            ui_toast::show(Toast::error(format!("{} change(s) could not be undone", report.skipped.len())), cx);
        }
        self.conversation.entries.push(ChatEntry::Step(note));
        self.persist();
        self.scroll_to_bottom();
        cx.notify();
    }

    pub(crate) fn toggle_review(&mut self, cx: &mut Context<Self>) {
        self.set_review(!self.preferences.review_changes, cx);
    }

    /// What waits already goes on waiting.
    pub(crate) fn set_review(&mut self, on: bool, cx: &mut Context<Self>) {
        self.preferences.review_changes = on;
        self.preferences.save();
        cx.notify();
    }

    /// "N changes waiting · Discard all · Apply all", above the composer.
    pub(crate) fn render_review_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let waiting = self.journal_lock().pending().count();
        if waiting == 0 || self.busy {
            return None;
        }
        let tk = tokens(cx);
        let label = if waiting == 1 { "1 change waiting for review".to_string() } else { format!("{waiting} changes waiting for review") };
        Some(
            h_flex()
                .flex_none()
                .items_center()
                .gap(space::SM)
                .child(div().flex_1().min_w_0().text_size(px(text_size::caption())).text_color(tk.warning).child(label))
                .child(ui_button("chat-discard-all", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Discard all").on_click(cx.listener(|this, _, _, cx| this.discard_all(cx))))
                .child(ui_button("chat-apply-all", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx).child(button_icon("check", icon::SM)).child("Apply all").on_click(cx.listener(|this, _, _, cx| this.apply_all(cx)))),
        )
    }
}
