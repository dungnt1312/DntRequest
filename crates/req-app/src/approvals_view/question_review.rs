//! A question of an agent nobody answered in time: all it said, and below that the yes for the next time.

use super::ApprovalsView;
use super::inbox_row::Row;
use crate::action_summary_view::risk_icon;
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_button::ButtonVariant;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::approvals_inbox::{ShownQuestion, ShownRow, allow_next_time};
use req_core::project_ref::ProjectKey;

const LABEL_W: f32 = 96.;

fn shown_row(row: &ShownRow, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .gap(space::MD)
        .items_start()
        .child(div().flex_none().w(px(LABEL_W)).text_color(tk.text_secondary).child(row.label.clone()))
        .when(row.risk, |d| d.text_color(tk.warning).child(risk_icon(cx)))
        .child(div().flex_1().min_w_0().when(row.risk || row.label == "Goes to", |d| d.font_weight(FontWeight::SEMIBOLD)).child(row.text.clone()))
}

impl ApprovalsView {
    pub(super) fn shows_question(&self, project: &ProjectKey, id: u64) -> bool {
        self.opened_question.as_ref() == Some(&(project.clone(), id))
    }

    /// "Show question" of a row.
    pub(super) fn question_button(&self, row: Row, id: u64, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = row.0.key.clone();
        let open = self.shows_question(&key, id);
        let (icon, label) = if open { ("chevron-up", "Hide question") } else { ("chevron-down", "Show question") };
        self.button("question", row, icon, label, ButtonVariant::Secondary, cx).on_click(cx.listener(move |this, _, _, cx| {
            this.opened_question = if open { None } else { Some((key.clone(), id)) };
            cx.notify();
        }))
    }

    pub(super) fn render_question(&self, row: Row, question: &ShownQuestion, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let (item, ws) = (row.1.clone(), row.0.workspace.clone());
        let rows: Vec<Div> = question.rows.iter().map(|line| shown_row(line, cx)).collect();
        let allow = (!question.allowed).then(|| {
            self.button("allow-next-time", row, "check", "Allow next time", ButtonVariant::Primary, cx).on_click(cx.listener(move |this, _, _, cx| {
                let item = item.clone();
                let done = "Allowed once. When the agent makes exactly the same call within a day, it passes without a question.".to_string();
                this.decide(ws.clone(), move |ws| allow_next_time(ws, &item).map(|()| Some(done)), cx);
            }))
        });
        let note = if question.allowed { "Allowed once. \"Take back\" ends that." } else { "Nothing is done now. A yes counts once, for exactly this call, and ends after a day." };
        v_flex()
            .gap(space::MD)
            .p(space::LG)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border)
            .bg(tk.canvas)
            .child(v_flex().gap(space::SM).children(rows))
            .child(
                h_flex()
                    .gap(space::LG)
                    .items_center()
                    .child(div().flex_1().min_w_0().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(note))
                    .children(allow),
            )
    }
}
