//! One tool call as a card: label and state, the target, what a write changes with Apply /
//! Discard while staged, status and time for a send; arguments and result fold out.

use super::ChatSidebar;
use crate::action_summary_view::{SummaryText, diff_block, summary_rows, texts_of};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::action_summary::RISK_MARK;
use req_core::chat_change_journal::{ChangeState, JournalEntry};
use req_core::chat_history_store::hide_argument_values;
use req_core::text_diff::{DiffKind, DiffLine};
use serde_json::Value;

/// Lines of a diff or of the folded-out details that are drawn.
const MAX_DIFF_LINES: usize = 60;
const MAX_DETAIL_CHARS: usize = 1_500;
/// In a saved chat: a line that says what changes; `RISK_MARK` for a warning.
const LINE_MARK: char = ':';

pub(crate) struct ToolCard {
    pub call_id: String,
    /// What the tool does ("Save request shop/list").
    pub label: String,
    /// Extra line under the label: the send's status, an error.
    pub target: String,
    pub running: bool,
    pub failed: bool,
    /// What a write changes, as the question to the user and the activity log say it.
    pub lines: Vec<SummaryText>,
    /// Old and new values, folded out with the details.
    pub diff: Vec<DiffLine>,
    /// Journal entry of a write; its state is read when drawing.
    pub entry: Option<u64>,
    /// State of a card loaded from a saved chat.
    pub saved_status: Option<String>,
    details: String,
    expanded: bool,
}

fn clipped(text: &str) -> String {
    match text.char_indices().nth(MAX_DETAIL_CHARS) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_string(),
    }
}

impl ToolCard {
    pub fn running(call_id: String, name: String, label: String, args: &Value) -> Self {
        // The value of a variable, also one of an imported environment, may be a secret: not repeated on screen.
        let mut args = args.clone();
        hide_argument_values(&name, &mut args);
        let details = clipped(&format!("{name} {args}"));
        Self { call_id, label, target: String::new(), running: true, failed: false, lines: Vec::new(), diff: Vec::new(), entry: None, saved_status: None, details, expanded: false }
    }

    pub fn saved(label: String, target: String, status: String, diff: Vec<(char, String)>) -> Self {
        let (lines, diff): (Vec<_>, Vec<_>) = diff.into_iter().partition(|(mark, _)| [LINE_MARK, RISK_MARK].contains(mark));
        let lines = lines.into_iter().map(|(mark, text)| SummaryText { risk: mark == RISK_MARK, text }).collect();
        let diff = diff
            .into_iter()
            .map(|(mark, text)| DiffLine { kind: match mark { '+' => DiffKind::Added, '-' => DiffKind::Removed, _ => DiffKind::Same }, text })
            .collect();
        let failed = status == "failed";
        Self { call_id: String::new(), label, target, running: false, failed, lines, diff, entry: None, saved_status: Some(status), details: String::new(), expanded: false }
    }

    pub fn finish(&mut self, result: &Value, failed: bool, change: Option<&JournalEntry>) {
        self.running = false;
        self.failed = failed;
        if let Some(change) = change {
            self.entry = Some(change.id);
            self.lines = texts_of(&change.summary);
            self.diff = change.summary.details.clone();
        }
        if let Some(error) = result["error"].as_str() {
            self.target = error.to_string();
        } else if let Some(status) = result["status"].as_u64() {
            let text = result["status_text"].as_str().unwrap_or_default();
            self.target = format!("{status} {text} · {} ms", result["elapsed_ms"].as_u64().unwrap_or(0));
        } else if result["deleted"] == false {
            self.target = "Refused: nothing was deleted".into();
        }
        self.details = clipped(&format!("{}\n{result}", self.details));
    }

    /// Lines and diff for the file of the chat, each with its mark.
    pub fn saved_rows(&self) -> Vec<(char, String)> {
        let diff_mark = |kind| match kind {
            DiffKind::Added => '+',
            DiffKind::Removed => '-',
            DiffKind::Same => ' ',
        };
        let lines = self.lines.iter().map(|line| (if line.risk { RISK_MARK } else { LINE_MARK }, line.text.clone()));
        lines.chain(self.diff.iter().map(|line| (diff_mark(line.kind), line.text.clone()))).collect()
    }

    /// The word shown (and saved) for this card.
    pub fn status(&self, state: Option<ChangeState>) -> String {
        if self.running {
            return "running".into();
        }
        if self.failed {
            return "failed".into();
        }
        match state {
            Some(ChangeState::Pending) => "waiting for review".into(),
            Some(ChangeState::Applied) => "applied".into(),
            Some(ChangeState::Discarded) => "discarded".into(),
            Some(ChangeState::Undone) => "undone".into(),
            None => self.saved_status.clone().unwrap_or_else(|| "done".into()),
        }
    }
}

impl ChatSidebar {
    pub(super) fn card_state(&self, card: &ToolCard) -> Option<ChangeState> {
        card.entry.and_then(|id| self.journal_lock().entry(id).map(|e| e.state))
    }

    fn toggle_card(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(super::ChatEntry::Tool(card)) = self.conversation.entries.get_mut(index) {
            card.expanded = !card.expanded;
            cx.notify();
        }
    }

    pub(super) fn render_tool_card(&self, index: usize, card: &ToolCard, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let state = self.card_state(card);
        let status = card.status(state);
        let tone = match status.as_str() {
            "failed" => tk.danger,
            "waiting for review" => tk.warning,
            "applied" => tk.success,
            _ => tk.text_tertiary,
        };
        let icon = match () {
            _ if card.failed => "alert-circle",
            _ if card.running => "clock",
            _ if !(card.lines.is_empty() && card.diff.is_empty()) => "edit",
            _ => "check",
        };
        let head = h_flex()
            .id(("chat-card-head", index))
            .items_center()
            .gap(space::SM)
            .cursor_pointer()
            .child(div().flex_none().text_color(tone).child(button_icon(icon, icon::MD)))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(card.label.clone()))
            .child(div().flex_none().text_size(px(text_size::micro())).text_color(tone).child(status))
            .child(div().flex_none().text_color(tk.text_tertiary).child(button_icon(if card.expanded { "chevron-down" } else { "chevron-right" }, icon::SM)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_card(index, cx)));
        let changes = (!card.lines.is_empty()).then(|| summary_rows(&card.lines, cx));
        // Chats saved by an older version have the diff only.
        let diff = (!card.diff.is_empty() && (card.expanded || card.lines.is_empty())).then(|| diff_block(&card.diff, MAX_DIFF_LINES, cx));
        let actions = card.entry.filter(|_| state == Some(ChangeState::Pending) && !self.busy).map(|entry| {
            h_flex()
                .justify_end()
                .gap(space::SM)
                .child(ui_button(("chat-card-discard", index), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Discard").on_click(cx.listener(move |this, _, _, cx| this.discard_change(entry, cx))))
                .child(ui_button(("chat-card-apply", index), ButtonVariant::Primary, ButtonSize::Sm, false, false, cx).child("Apply").on_click(cx.listener(move |this, _, _, cx| this.apply_change(entry, cx))))
        });
        v_flex()
            .gap(space::SM)
            .px(space::MD)
            .py(space::SM)
            .rounded(px(radius::LG))
            .border_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .text_size(px(text_size::caption()))
            .child(head)
            .when(!card.target.is_empty(), |d| d.child(div().text_color(if card.failed { tk.danger } else { tk.text_secondary }).child(card.target.clone())))
            .children(changes)
            .children(diff)
            .when(card.expanded && !card.details.is_empty(), |d| {
                d.child(div().font_family("Consolas").text_size(px(text_size::micro())).text_color(tk.text_secondary).child(card.details.clone()))
            })
            .children(actions)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::ToolCard;
    use serde_json::json;

    #[test]
    fn a_card_shows_no_value_of_a_variable() {
        const VALUE: &str = "value-7a6b5c4d3e2f";
        for (tool, args) in [
            ("set_environment_variable", json!({"key": "token", "value": VALUE})),
            ("set_variables", json!({"variables": [{"key": "token", "value": VALUE}]})),
            ("import_collection", json!({"collection": "token", "text": json!({"values": [{"key": "a", "value": VALUE}]}).to_string()})),
        ] {
            let mut card = ToolCard::running("1".into(), tool.into(), "label".into(), &args);
            card.finish(&json!({"saved": true}), false, None);
            assert!(card.details.contains("token") && card.details.contains("(hidden)") && !card.details.contains(VALUE), "{}", card.details);
        }
    }
}
