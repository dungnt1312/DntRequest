//! "Waiting for confirmation" under a value panel the user did not make: what would be collected, and the
//! button. The yes counts for exactly what the card shows (`value_panel_approvals`).

use super::DashboardView;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::response_value_rule::ValueSource;
use req_core::value_panel_approvals::{WaitingValuePanel, confirm_shown_value_panel};

/// In place of the chart.
pub(super) fn waiting_chart(cx: &App) -> AnyElement {
    let tk = tokens(cx);
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(space::XS)
        .child(ui_badge("Waiting for confirmation", Tone::Warning, cx))
        .child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child("Nothing is collected until you confirm this panel."))
        .into_any_element()
}

fn what_is_kept(panel: &WaitingValuePanel) -> String {
    let from = if panel.source == ValueSource::Header { "header " } else { "" };
    let sends = panel.environment.as_ref().map_or_else(|| "any environment".to_string(), |name| format!("environment {name}"));
    format!("Not made by you, or the panel or its request changed since. Would keep {from}{} of every response of {} with {sends}, logged ones and your own included. It sends {}.", panel.path, panel.request, panel.sends())
}

impl DashboardView {
    pub(super) fn confirmation_row(&self, index: usize, waiting: &WaitingValuePanel, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let shown = waiting.clone();
        h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .text_size(px(text_size::caption()))
            .child(div().flex_1().min_w_0().text_color(tk.text_secondary).child(what_is_kept(waiting)))
            .child(
                ui_button(("panel-confirm", index), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                    .child(button_icon("check", icon::SM))
                    .child("Confirm")
                    .on_click(cx.listener(move |this, _, _, cx| this.confirm(shown.clone(), cx))),
            )
    }

    fn confirm(&mut self, shown: WaitingValuePanel, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let task = cx.background_spawn(async move { confirm_shown_value_panel(&ws, &shown) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if let Err(err) = result {
                    ui_toast::show(Toast::error(format!("{err:#}")), cx);
                }
                // A read under way still has the card that waits.
                this.again = this.loading;
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }
}
