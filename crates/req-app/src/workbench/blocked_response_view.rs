//! The response area of a send that never left: blocked by the egress guard (with a button that asks
//! whether to allow the host, and resends) or denied by the caller policy.

use super::Workbench;
use crate::design_tokens::{icon, space, tokens};
use crate::ui::ui_badges::Tone;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use super::response_state::ResponsePanel;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::hook_review::HOOK_WAITS;

impl Workbench {
    pub(super) fn render_blocked_send(&self, id: u64, reason: &str, add_host: Option<&(String, String)>, panel: &Entity<ResponsePanel>, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let add = add_host.map(|(host, collection)| {
            let (host, collection) = (host.clone(), collection.clone());
            h_flex()
                .gap(space::MD)
                .items_center()
                .flex_wrap()
                .child(
                    ui_button("response-allow-host", ButtonVariant::Primary, ButtonSize::Md, false, false, cx)
                        .child(button_icon("plus", icon::MD))
                        .child(format!("Add {host} to allowed hosts…"))
                        .on_click(cx.listener(move |this, _, window, cx| this.allow_host_and_resend(id, &collection, &host, window, cx))),
                )
                .child(div().text_color(tk.text_secondary).child("Asks you first, then sends again."))
        });
        // Leads to the script; the yes is given there, with the text in view.
        let review = reason.starts_with(HOOK_WAITS).then(|| {
            h_flex().child(
                ui_button("response-review-hooks", ButtonVariant::Primary, ButtonSize::Md, false, false, cx)
                    .child(button_icon("external-link", icon::MD))
                    .child("Review hooks")
                    .on_click(cx.listener(|this, _, window, cx| this.show_waiting_hooks(window, cx))),
            )
        });
        v_flex()
            .size_full()
            .gap(space::MD)
            .child(ui_feedback(Tone::Danger, Some("Blocked: nothing was sent".into()), reason.to_string(), None, cx))
            .children(add)
            .children(review)
            .children(self.render_hooks_that_ran(panel, cx))
    }

    /// Below a send that ended without an answer.
    pub(super) fn render_hooks_that_ran(&self, panel: &Entity<ResponsePanel>, cx: &App) -> Option<Stateful<Div>> {
        let hooks = panel.read(cx).hooks.clone();
        (!hooks.read(cx).notes().is_empty()).then(|| div().id("hooks-that-ran").flex_1().min_h_0().overflow_y_scroll().child(hooks))
    }

    pub(super) fn render_denied_send(&self, reason: &str, cx: &mut Context<Self>) -> Div {
        v_flex().size_full().child(ui_feedback(Tone::Warning, Some("Denied: nothing was sent".into()), reason.to_string(), None, cx))
    }
}
