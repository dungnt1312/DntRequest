//! One line of the transcript: the owner's bubble (screenshots, attached chips), the answer, a
//! tool card, the footer of a turn, a note or an error.

use super::chat_composer::context_chip;
use super::{ChatEntry, ChatSidebar};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_badges::Tone;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;

pub(super) const THUMB_PX: f32 = 56.;

pub(super) fn thumbnail(image: &Arc<Image>) -> Div {
    div().size(px(THUMB_PX)).rounded(px(radius::MD)).overflow_hidden().child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
}

impl ChatSidebar {
    pub(super) fn render_entry(&self, index: usize, entry: &ChatEntry, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        match entry {
            ChatEntry::User { text, images, chips } => h_flex()
                .justify_end()
                .child(
                    v_flex()
                        .max_w(relative(0.88))
                        .gap(space::SM)
                        .px(space::MD)
                        .py(space::SM)
                        .rounded(px(radius::LG))
                        .bg(tk.fill_secondary)
                        .when(!images.is_empty(), |d| d.child(h_flex().gap(space::SM).flex_wrap().children(images.iter().map(thumbnail))))
                        .when(!chips.is_empty(), |d| d.child(h_flex().gap(space::XS).flex_wrap().children(chips.iter().map(|c| context_chip(c.clone(), cx)))))
                        .when(!text.is_empty(), |d| d.child(text.clone())),
                )
                .into_any_element(),
            ChatEntry::Step(label) => div().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(format!("↳ {label}")).into_any_element(),
            ChatEntry::Assistant { raw } => TextView::markdown(SharedString::from(format!("chat-answer-{index}")), raw.clone())
                .selectable(true)
                .into_any_element(),
            ChatEntry::Tool(card) => self.render_tool_card(index, card, cx),
            ChatEntry::TurnEnd { turn, prompt, completion } => {
                let turn = *turn;
                let undo = !self.busy && self.journal_lock().can_undo(turn);
                h_flex()
                    .items_center()
                    .gap(space::MD)
                    .text_size(px(text_size::micro()))
                    .text_color(tk.text_tertiary)
                    .child(div().flex_1().when(*prompt + *completion > 0, |d| d.child(format!("{prompt} tokens in · {completion} out"))))
                    .when(undo, |d| {
                        d.child(
                            ui_button(("chat-undo-turn", index), ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
                                .child(button_icon("refresh", icon::SM))
                                .child("Undo this turn")
                                .on_click(cx.listener(move |this, _, _, cx| this.undo_turn(turn, cx))),
                        )
                    })
                    .into_any_element()
            }
            ChatEntry::Error(message) => ui_feedback(Tone::Danger, None, message.clone(), None, cx).into_any_element(),
        }
    }
}
