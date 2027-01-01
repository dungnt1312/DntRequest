//! The 40px header holds what the whole window shares: logo (its tooltip names the app); the profile, once there is more than one; the search field
//! (`app_header_search`) between two areas to drag the window by; Monitor, Approvals, AI chat and Settings; caption
//! buttons. Project and environment belong to a panel and are chosen in its context bar. The collection tree and "keep on top" have no button here: Ctrl+B, Ctrl+Shift+A and the command palette switch them.

use crate::app_commands::{CommandId, with_shortcut};
use crate::app_assets::app_logo;
use crate::app_header_search::HeaderFit;
use crate::app_root::AppRoot;
use crate::design_tokens::{DOT, HEADER_H, THEME_SWITCH_ENABLED, WINDOW_CONTROLS_W, icon, space, tokens};
use crate::shell::window_controls::render_window_controls;
use crate::single_instance_guard::APP_TITLE;
use crate::ui::ui_badges::ui_count_badge;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Empty space of the header: the window is moved by it.
fn drag_area() -> Div {
    div().h_full().flex_1().min_w(space::MD).window_control_area(WindowControlArea::Drag)
}

impl AppRoot {
    pub(crate) fn render_header(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let is_dark = cx.theme().mode.is_dark();
        // Only while what the button opens is closed: a tooltip would stay over it after the click.
        let tip = |text: &str, id: CommandId| {
            let text = with_shortcut(text, id);
            move |window: &mut Window, cx: &mut App| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
        };
        let fit = HeaderFit::new(f32::from(window.viewport_size().width), Self::profile_chip_room(cx));
        let failing = crate::schedule_service::status(cx).read(cx).failing_checks > 0;
        let waiting = self.approvals.read(cx).count();
        h_flex()
            .id("app-header")
            .relative()
            .flex_none()
            .h(px(HEADER_H))
            .items_center()
            .gap(space::MD)
            .pl(space::MD)
            .pr(px(WINDOW_CONTROLS_W))
            .border_b_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .child(
                // Also a place to drag the window by.
                h_flex()
                    .id("app-logo")
                    .flex_none()
                    .h_full()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(APP_TITLE).build(window, cx))
                    .child(app_logo(icon::LOGO)),
            )
            .children(self.render_profile_chip(cx))
            .child(drag_area())
            .child(self.render_header_search(fit.search, cx))
            .child(drag_area())
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::XS)
                    .pr(space::MD)
                    .child(
                        ui_button("monitor-toggle", ButtonVariant::Ghost, ButtonSize::Sm, !fit.monitor_label && !failing, false, cx)
                            .when(self.monitor_open, |d| d.text_color(tk.accent_text).bg(tk.fill_secondary))
                            .child(button_icon("chart", icon::LG))
                            .when(fit.monitor_label, |d| d.child("Monitor"))
                            // A scheduled check is failing.
                            .when(failing, |d| d.child(div().id("monitor-alert").flex_none().size(px(DOT)).rounded_full().bg(tk.danger)))
                            .when(!self.monitor_open, |d| d.tooltip(tip("Monitor: request log and statistics", CommandId::OpenMonitor)))
                            .on_click(cx.listener(|root, _, window, cx| root.toggle_monitor(window, cx))),
                    )
                    .child(
                        ui_button("approvals-toggle", ButtonVariant::Ghost, ButtonSize::Sm, waiting == 0, false, cx)
                            .when(self.approvals_open, |d| d.text_color(tk.accent_text).bg(tk.fill_secondary))
                            .child(button_icon("bell", icon::LG))
                            .when(waiting > 0, |d| d.child(ui_count_badge(waiting, true, cx)))
                            .when(!self.approvals_open, |d| d.tooltip(tip("Approvals: what waits for you", CommandId::OpenApprovals)))
                            .on_click(cx.listener(|root, _, window, cx| root.toggle_approvals(window, cx))),
                    )
                    .child(
                        ui_button("chat-toggle", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                            .when(self.prefs.chat_open, |d| d.text_color(tk.accent_text).bg(tk.fill_secondary))
                            .child(button_icon("chat", icon::LG))
                            .when(!self.prefs.chat_open, |d| d.tooltip(tip("AI assistant", CommandId::ToggleChat)))
                            .on_click(cx.listener(|root, _, window, cx| root.toggle_chat(window, cx))),
                    )
                    .child(
                        ui_button("settings", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                            .when(self.settings_open, |d| d.text_color(tk.accent_text).bg(tk.fill_secondary))
                            .child(button_icon("settings", icon::LG))
                            .when(!self.settings_open, |d| d.tooltip(tip("Settings", CommandId::OpenSettings)))
                            .on_click(cx.listener(|root, _, window, cx| root.toggle_settings(window, cx))),
                    )
                    .when(THEME_SWITCH_ENABLED, |d| {
                        d.child(
                            ui_button("theme", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                                .child(button_icon(if is_dark { "sun" } else { "moon" }, icon::LG))
                                .tooltip(tip("Toggle light / dark theme", CommandId::ToggleTheme))
                                .on_click(cx.listener(move |root, _, window, cx| root.set_dark(!is_dark, window, cx))),
                        )
                    }),
            )
            .child(render_window_controls(window, cx))
    }
}
