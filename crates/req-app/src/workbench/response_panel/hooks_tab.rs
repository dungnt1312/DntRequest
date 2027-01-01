//! The Hooks tab of a response, also below a send that had no answer: what each hook printed, changed, stored and sent,
//! or why it failed. Everything is from the masked record of the send; what a script printed is drawn like a script
//! that waits, with a mark for whatever could mislead.

use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::script_diff_view::ScriptDiffView;
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_layout::ui_card;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::hook_run_note::HookRunNote;
use req_core::script_review_text::plain_lines;
use req_core::send_record::MaskedSendRecord;
use req_core::shown_text::one_line;

const MAX_CHARS: usize = 2_000;
/// Padding and line of the card around a console.
const CARD_W: f32 = 26.;

/// "Hooks (2)"; "Hooks (1 failed)".
pub(super) fn hooks_label(notes: &[HookRunNote]) -> String {
    match notes.iter().filter(|note| note.error.is_some()).count() {
        0 => format!("Hooks ({})", notes.len()),
        failed => format!("Hooks ({failed} failed)"),
    }
}

/// What a hook did, one line each.
fn deeds(note: &HookRunNote) -> Vec<(&'static str, String)> {
    let line = |label, names: &[String]| (!names.is_empty()).then(|| (label, one_line(&names.join(", "), MAX_CHARS)));
    [line("Changed", &note.changes), line("Set", &note.set), line("Refreshed", &note.refreshed), line("Sent", &note.sent), line("Note", &note.remarks)].into_iter().flatten().collect()
}

/// Of the masked record of a send.
#[derive(Clone, Default)]
pub(crate) struct HooksOfSend {
    pub notes: Vec<HookRunNote>,
    /// Set when they sent requests, which stand under it in the log.
    pub send_id: Option<String>,
    /// Why it was sent twice.
    pub retried: Option<String>,
}

impl HooksOfSend {
    pub fn of(record: &MaskedSendRecord) -> Self {
        Self { notes: record.hooks.clone(), send_id: record.send_id.clone(), retried: record.retried.clone() }
    }
}

/// "Show in Monitor" was pressed: the send with this id, and below it what its hooks sent.
pub(crate) struct ShowSentRequests(pub String);

impl EventEmitter<ShowSentRequests> for HookOutput {}

#[derive(Default)]
pub(crate) struct HookOutput {
    of: HooksOfSend,
    /// Of the note at the same place, when it printed something.
    consoles: Vec<Option<Entity<ScriptDiffView>>>,
}

impl HookOutput {
    pub fn notes(&self) -> &[HookRunNote] {
        &self.of.notes
    }

    pub fn of_send(&self) -> HooksOfSend {
        self.of.clone()
    }

    pub fn show(&mut self, of: HooksOfSend, cx: &mut Context<Self>) {
        self.consoles = of.notes.iter().map(|note| (!note.console.is_empty()).then(|| cx.new(|_| ScriptDiffView::new(plain_lines(note.console.trim_end_matches('\n')))))).collect();
        self.of = of;
        cx.notify();
    }

    pub fn set_width(&mut self, width: f32, cx: &mut App) {
        self.consoles.iter().flatten().for_each(|console| console.update(cx, |console, _| console.set_width(width - CARD_W)));
    }
}

impl Render for HookOutput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let small = |text: String| div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let cards = self.of.notes.iter().zip(&self.consoles).enumerate().map(|(index, (note, console))| {
            let title = h_flex()
                .items_center()
                .gap(space::MD)
                .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(one_line(&note.name, MAX_CHARS)))
                .child(small(format!("{} ms", note.time_ms)).flex_none())
                .children(note.error.is_some().then(|| ui_badge("Failed", Tone::Danger, cx)));
            let waits = (!note.waiting.is_empty()).then(|| div().text_size(px(text_size::caption())).text_color(tk.warning).child(format!("Waiting for your yes in Approvals to write: {}", one_line(&note.waiting.join(", "), MAX_CHARS))));
            let rows = self.of.send_id.clone().filter(|_| !note.sent.is_empty()).map(|id| {
                let open = ui_button(("hook-sent", index), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("activity", icon::SM)).child("Show in Monitor");
                h_flex().child(open.on_click(cx.listener(move |_, _, _, cx| cx.emit(ShowSentRequests(id.clone())))))
            });
            let deeds = deeds(note);
            let nothing = (deeds.is_empty() && waits.is_none() && note.error.is_none() && console.is_none()).then(|| small("It ran and changed nothing.".into()));
            ui_card(cx)
                .flex_none()
                .gap(space::SM)
                .child(title)
                .children(note.error.as_ref().map(|error| div().text_color(tk.danger).child(one_line(error, MAX_CHARS))))
                .children(deeds.into_iter().map(|(label, names)| small(format!("{label}: {names}"))))
                .children(waits)
                .children(rows)
                .children(nothing)
                .children(console.clone())
        });
        let cards: Vec<_> = cards.collect();
        v_flex().w_full().gap(space::MD).children(self.of.retried.as_ref().map(|why| small(one_line(why, MAX_CHARS)))).children(cards)
    }
}

#[cfg(test)]
mod tests {
    use super::{deeds, hooks_label};
    use req_core::hook_run_note::HookRunNote;

    #[test]
    fn a_failed_hook_is_in_the_label() {
        let fine = HookRunNote { name: "request before".into(), ..Default::default() };
        let failed = HookRunNote { error: Some("line 1: no".into()), ..fine.clone() };
        assert_eq!(hooks_label(&[fine.clone(), fine.clone()]), "Hooks (2)");
        assert_eq!(hooks_label(&[fine, failed]), "Hooks (1 failed)");
    }

    #[test]
    fn names_of_what_was_changed_stay_on_their_line() {
        let note = HookRunNote { changes: vec!["header X-A".into(), "header X\nSet: token".into()], sent: vec!["auth/login".into()], refreshed: vec!["token".into()], remarks: vec!["already retried once".into()], ..Default::default() };
        let deeds = deeds(&note);
        assert_eq!(deeds.iter().map(|(label, _)| *label).collect::<Vec<_>>(), ["Changed", "Refreshed", "Sent", "Note"]);
        assert!(!deeds[0].1.contains('\n'));
    }
}
