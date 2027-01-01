//! The chat's provider settings live in Settings > AI chat (`settings_view`). The panel only takes
//! the saved values (`apply_settings`, which also updates the app-wide `ai_ready_gate`) and, while
//! no provider is set, is locked: a centred empty state (icon, one sentence, "Set up AI" opening
//! that section) above a disabled composer. It unlocks as soon as valid settings are saved.

use super::ChatSidebar;
use super::chat_panel_render::OpenAiSettings;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::llm_provider_settings::LlmSettings;

impl ChatSidebar {
    /// Values saved in the settings window.
    pub fn apply_settings(&mut self, settings: LlmSettings, cx: &mut Context<Self>) {
        crate::ai_ready_gate::set_ai_ready(settings.is_configured(), cx);
        self.llm = settings;
        cx.notify();
    }

    /// Locked panel body: icon, why, and the one way forward. Wraps freely at any panel width.
    pub(crate) fn render_locked_state(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        v_flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(space::LG)
            .px(space::LG)
            .child(
                div()
                    .size(px(48.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(tk.fill_secondary)
                    .text_color(tk.text_secondary)
                    .child(button_icon("chat", 24.)),
            )
            .child(div().text_size(px(text_size::headline())).font_weight(FontWeight::SEMIBOLD).text_center().child("AI is not set up"))
            .child(
                div()
                    .w_full()
                    .max_w(px(320.))
                    .text_center()
                    .text_size(px(text_size::caption()))
                    .text_color(tk.text_secondary)
                    .child("Enter your AI provider's Base URL and Model (and API key if needed) to have AI create, edit and run requests."),
            )
            .child(
                ui_button("chat-open-settings", ButtonVariant::Primary, ButtonSize::Md, false, false, cx)
                    .child(button_icon("settings", icon::MD))
                    .child("Set up AI")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenAiSettings))),
            )
    }

    /// Disabled look-alike of the composer (no input, Send disabled) while the AI is not configured.
    pub(crate) fn render_locked_composer(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        v_flex()
            .flex_none()
            .gap(space::SM)
            .p(space::MD)
            .rounded(px(radius::LG))
            .border_1()
            .border_color(tk.border)
            .bg(tk.surface_subtle)
            .child(div().py(space::XS).text_size(px(text_size::caption())).text_color(tk.text_disabled).child("Set up AI to start asking…"))
            .child(
                h_flex().items_center().child(div().flex_1()).child(
                    ui_button("chat-send-locked", ButtonVariant::Primary, ButtonSize::Sm, false, true, cx)
                        .child(button_icon("send", icon::SM))
                        .child("Send")
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(crate::ai_ready_gate::AI_LOCKED_TIP).build(window, cx)),
                ),
            )
    }
}
