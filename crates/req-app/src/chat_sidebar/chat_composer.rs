//! The composer: attached screenshots and context chips, the growing input with the `@` list above
//! it, and the row of buttons (image, mention, last response, review switch, Send / Stop).

use super::ChatSidebar;
use super::chat_entry_render::thumbnail;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// A small tag naming something attached to a question.
pub(super) fn context_chip(label: String, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .items_center()
        .gap(space::XS)
        .px(space::SM)
        .py(px(1.))
        .rounded(px(radius::MD))
        .border_1()
        .border_color(tk.border_strong)
        .text_size(px(text_size::micro()))
        .text_color(tk.accent_text)
        .child(label)
}

fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
}

impl ChatSidebar {
    pub(super) fn render_composer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let weak = cx.entity().downgrade();
        let images: Vec<Div> = self.conversation.attachments.iter().enumerate().map(|(i, a)| {
            div().relative().child(thumbnail(&a.preview)).child(
                div()
                    .id(("chat-attachment-remove", i))
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .rounded_full()
                    .bg(tk.scrim)
                    .text_color(tk.text)
                    .cursor_pointer()
                    .child(button_icon("close", icon::SM))
                    .on_click(cx.listener(move |this, _, _, cx| this.remove_attachment(i, cx))),
            )
        })
        .collect();
        let chips: Vec<Div> = self
            .conversation
            .chips
            .iter()
            .enumerate()
            .map(|(i, chip)| {
                context_chip(chip.label(), cx).child(
                    div()
                        .id(("chat-chip-remove", i))
                        .cursor_pointer()
                        .child(button_icon("close", icon::SM))
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_chip(i, cx))),
                )
            })
            .collect();
        let review = self.preferences.review_changes;
        let elsewhere = self.elsewhere(cx);
        let buttons = h_flex()
            .items_center()
            .gap(space::XS)
            .child(
                ui_button("chat-attach", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                    .child(button_icon("image", icon::LG))
                    .tooltip(tip("Attach image (or Ctrl+V). Images are sent as they are: secrets in them are not masked"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_images(cx))),
            )
            .child(
                ui_button("chat-mention", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                    .child("@")
                    .tooltip(tip("Mention a request, folder or environment (or type @)"))
                    .on_click(cx.listener(|this, _, window, cx| this.start_mention(window, cx))),
            )
            .child(
                ui_button("chat-last-response", ButtonVariant::Ghost, ButtonSize::Sm, true, elsewhere.is_some(), cx)
                    .child(button_icon("download", icon::MD))
                    .map(|d| match elsewhere {
                        None => d.tooltip(tip("Attach last response (secrets masked)")).on_click(cx.listener(|this, _, _, cx| this.attach_last_response(cx))),
                        Some(elsewhere) => d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(elsewhere.reason()).build(window, cx)),
                    }),
            )
            .child(
                ui_button("chat-review", ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
                    .text_size(px(text_size::micro()))
                    .text_color(if review { tk.accent_text } else { tk.text_tertiary })
                    .child(if review { "Review: on" } else { "Review: off" })
                    .tooltip(tip("On: AI changes wait for Apply. Off: written at once."))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_review(cx))),
            )
            .child(self.render_place(cx))
            .child(if self.busy {
                ui_button("chat-stop", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                    .child(button_icon("stop", icon::SM))
                    .child("Stop")
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
            } else {
                ui_button("chat-send", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx)
                    .child(button_icon("send", icon::SM))
                    .child("Send")
                    .tooltip(tip("Send (Enter). Shift+Enter starts a new line"))
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
            });
        v_flex()
            .flex_none()
            .gap(space::SM)
            .p(space::MD)
            .rounded(px(radius::LG))
            .border_1()
            // The frame is the border of the text area in it.
            .border_color(if self.input.focus_handle(cx).is_focused(window) { tk.fb_blue } else { tk.border_strong })
            .bg(tk.surface)
            .children(self.render_mention_picker(cx))
            .when(!self.conversation.attachments.is_empty(), |d| d.child(h_flex().gap(space::SM).flex_wrap().children(images)).child(div().text_size(px(text_size::micro())).text_color(tk.warning).child("Images are sent as they are: check that they show no secret.")))
            .when(!chips.is_empty(), |d| d.child(h_flex().gap(space::XS).flex_wrap().children(chips)))
            .child(Textarea::new(&self.input).appearance(false).text_size(px(text_size::body())).on_paste(Self::paste_handler(weak)))
            .child(buttons)
    }
}
