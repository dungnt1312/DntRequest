//! What the chat panel says about its project: the bar when the focused panel shows another one, and the
//! "shop · dev" of the composer.

use super::ChatSidebar;
use super::chat_project::label;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_badges::Tone;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

/// The chat's project is not the one in the focused panel.
pub(super) struct Elsewhere {
    pub chat: String,
    pub focused: String,
    /// What has to be done to go on with this chat.
    pub missing: Option<String>,
}

impl Elsewhere {
    pub fn reason(&self) -> String {
        format!("This chat works in {}. The focused panel shows {}.", self.chat, self.focused)
    }
}

impl ChatSidebar {
    pub(super) fn elsewhere(&self, cx: &App) -> Option<Elsewhere> {
        let focused = self.focused_panel()?;
        if self.focused_panel_of_project(cx).is_some() {
            return None;
        }
        Some(Elsewhere { chat: self.project_label(cx), focused: label(focused.read(cx).workspace().as_ref(), cx), missing: self.ensure_project_is_open(cx).err().map(|error| error.to_string()) })
    }

    /// "shop · dev": where the running turn works, else where the next one will.
    pub(super) fn place_text(&self, cx: &App) -> String {
        if let Some(place) = self.turn_place.as_ref().filter(|_| self.busy) {
            return place.clone();
        }
        let project = self.project_label(cx);
        match self.panel(cx).and_then(|panel| panel.read(cx).shown_environment()) {
            Some(environment) => format!("{project} · {environment}"),
            None => project,
        }
    }

    pub(super) fn render_project_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let elsewhere = self.elsewhere(cx)?;
        let name = |name: &str| div().font_weight(FontWeight::SEMIBOLD).text_color(tokens(cx).text).child(name.to_string());
        let words = |text: &'static str| div().child(text);
        let gap = px(4.);
        let body = v_flex()
            .gap(space::MD)
            .child(
                v_flex()
                    .child(h_flex().flex_wrap().gap_x(gap).child(words("This chat works in")).child(name(&elsewhere.chat)))
                    .child(h_flex().flex_wrap().gap_x(gap).child(words("The focused panel shows")).child(name(&elsewhere.focused)))
                    .children(elsewhere.missing.map(|missing| div().text_color(tokens(cx).warning).child(missing))),
            )
            .child(
                h_flex().child(
                    ui_button("chat-new-in-project", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                        .child(button_icon("plus", icon::SM))
                        .child(format!("New chat in {}", elsewhere.focused))
                        .on_click(cx.listener(|this, _, _, cx| this.new_conversation(cx))),
                ),
            );
        Some(ui_feedback(Tone::Info, None, body, None, cx).flex_none())
    }

    /// Takes the room between the buttons of the composer.
    pub(super) fn render_place(&self, cx: &App) -> Stateful<Div> {
        let place = self.place_text(cx);
        let tip = format!("The next question works in {place}");
        div()
            .id("chat-place")
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(text_size::micro()))
            .text_color(tokens(cx).text_secondary)
            .child(place)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
    }
}