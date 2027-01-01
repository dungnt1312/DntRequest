//! "Needs approval" under a panel or check that waits: why, what a yes allows, and the button.

use crate::design_tokens::{icon, space, text_size, tokens};
use crate::send_question_rows::schedule_text;
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::schedule_runner::JobId;
use req_core::workspace_store::Workspace;

pub(super) fn approval_row(id: impl Into<ElementId>, ws: Workspace, job: JobId, reason: &str, every_minutes: u32, environment: Option<&str>, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .flex_none()
        .items_center()
        .gap(space::MD)
        .text_size(px(text_size::caption()))
        .child(ui_badge("Needs approval", Tone::Warning, cx))
        .child(div().flex_1().min_w_0().text_color(tk.text_secondary).child(format!("{}: {reason}.", schedule_text(every_minutes, environment))))
        .child(ui_button(id, ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("check", icon::SM)).child("Approve").on_click(move |_, _, cx| {
            cx.stop_propagation();
            crate::schedule_service::approve(ws.clone(), job.clone(), cx);
        }))
}
