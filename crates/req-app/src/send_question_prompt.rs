//! The one question prompt: "Send this request?", "Approve this schedule?", "Replace this secret?",
//! "Allow secrets to go to …?" or "Allow this action?", with Deny (the default) / Allow and the countdown to the automatic
//! "no". The text comes from `send_question_rows`, the keyboard rules from `send_question_keys`.

use crate::action_summary_view::{diff_block, risk_icon};
use crate::design_tokens::{HEADER_H, icon, radius, space, text_size, tokens};
use crate::send_question_keys::Stop;
use crate::send_question_queue::{Choice, SendPrompts};
use crate::send_question_rows::question_text;
use crate::send_question_wait::ANSWER_WITHIN;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::{ModalSize, modal_panel, modal_title};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Instant;

impl Render for SendPrompts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(front) = self.queue.front() else { return div().into_any_element() };
        let tk = tokens(cx);
        let (id, text) = (front.id, question_text(&front.question));
        let seconds = front.countdown.left(Instant::now()).unwrap_or(ANSWER_WITHIN).as_secs_f32().ceil() as u64;
        let waiting = self.queue.len() - 1;
        let summary = text.summary.unwrap_or_default();
        // A press of the button turns around what the question starts with.
        let open = self.details != summary.lists_items;
        let rows = text.rows.into_iter().map(|(label, value)| (label, value, false)).chain(summary.lines.into_iter().map(|line| (line.label, line.text, line.risk)));
        let rows: Vec<Div> = rows
            .map(|(label, value, risk)| {
                h_flex()
                    .gap(space::MD)
                    .items_start()
                    .child(div().flex_none().w(px(96.)).text_color(tk.text_secondary).child(label))
                    .when(risk, |d| d.text_color(tk.warning).child(risk_icon(cx)))
                    .child(div().flex_1().min_w_0().when(risk || label == "Goes to", |d| d.font_weight(FontWeight::SEMIBOLD)).child(value))
            })
            .collect();
        // The button Enter would press.
        let marked = |button: Stateful<Div>, stop: Stop| button.when(self.keys.on == stop, |b| b.border_color(tk.accent_text));
        let toggle = (!summary.details.is_empty()).then(|| {
            let (glyph, label) = if open { ("chevron-down", "Hide details") } else { ("chevron-right", "Show details") };
            let button = ui_button(("send-details", id as usize), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon(glyph, icon::SM)).child(label).on_click(cx.listener(|this, _, _, cx| {
                this.details = !this.details;
                cx.notify();
            }));
            h_flex().flex_none().child(marked(button, Stop::Details))
        });
        let details = (open && !summary.details.is_empty()).then(|| diff_block(&summary.details, summary.details.len(), cx));
        let deny = ui_button(("send-deny", id as usize), ButtonVariant::Primary, ButtonSize::Md, false, false, cx)
            .child(button_icon("close", icon::MD))
            .child("Deny")
            .on_click(cx.listener(move |this, _, _, cx| this.answer(id, Choice::Deny, cx)));
        let allow = ui_button(("send-allow", id as usize), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
            .child(button_icon(text.icon, icon::MD))
            .child("Allow")
            .on_click(cx.listener(move |this, _, _, cx| this.answer(id, Choice::Allow, cx)));
        let session = front.question.session().map(|(_, group)| {
            let button = ui_button(("send-allow-session", id as usize), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
                .child("Allow for this session")
                .tooltip(move |window, cx| Tooltip::new(format!("MCP agents may use the {} tools in this project without asking until the app closes. Settings > MCP server takes it back.", crate::mcp_manager_view::manager_widgets::group_title(group))).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.answer(id, Choice::AllowSession, cx)));
            marked(button, Stop::AllowSession)
        });
        let panel = modal_panel("send-question", ModalSize::Medium, cx)
            .track_focus(&self.focus)
            .max_w(px(560.))
            .p(space::XXL)
            .gap(space::LG)
            .child(modal_title(text.title))
            .child(div().child(text.lead))
            .child(v_flex().id("send-question-rows").min_h_0().track_scroll(&self.scroll).overflow_y_scroll().gap(space::SM).p(space::LG).rounded(px(radius::MD)).bg(tk.fill_secondary).children(rows).children(details))
            .children(toggle)
            .children(text.note.map(|note| div().text_color(tk.warning).child(note)))
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::MD)
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .text_size(px(text_size::caption()))
                            .text_color(tk.text_secondary)
                            .child(format!("Denied automatically in {seconds} s"))
                            .children((!self.keys.is_armed(Instant::now())).then(|| div().child("Keys count after a short pause in typing")))
                            .children((waiting > 0).then(|| div().child(format!("{waiting} more waiting")))),
                    )
                    .children(session)
                    .child(marked(deny, Stop::Deny))
                    .child(marked(allow, Stop::Allow)),
            );
        // Above everything but the header (the window stays movable and closable). It is the view's
        // root element, so it is positioned against the window, not against a wrapper.
        let layer = div().absolute().top(px(HEADER_H)).left_0().right_0().bottom_0().flex().items_center().justify_center().bg(tk.scrim).occlude().child(panel);
        deferred(layer).with_priority(30).into_any_element()
    }
}
