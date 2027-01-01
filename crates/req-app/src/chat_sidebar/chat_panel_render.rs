//! Chat panel layout: header (model, new chat, settings, close; only settings + close while the AI
//! is not configured, see `chat_settings_form`), the conversation (`chat_entry_render`), example
//! questions when empty, the delete question, the review bar and the composer (`chat_composer`).

use super::{ChatSidebar, PanelView};
use crate::action_summary_view::{summary_rows, texts_of};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_badges::Tone;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Asked by the root to close the panel (the header's × button).
pub struct CloseChat;
impl EventEmitter<CloseChat> for ChatSidebar {}

/// A question waits in the panel (the AI wants to delete): the root shows the panel.
pub struct NeedsAttention;
impl EventEmitter<NeedsAttention> for ChatSidebar {}

/// Asks the root to open Settings > AI chat.
pub struct OpenAiSettings;
impl EventEmitter<OpenAiSettings> for ChatSidebar {}

/// Example questions shown on an empty conversation (click = put in the input).
const SUGGESTIONS: [&str; 3] = [
    "Create a collection for this API: (paste the endpoint description, OpenAPI or a few cURL commands)",
    "Add a login request and save the token to an environment variable",
    "List the existing requests and suggest how to organise them",
];

impl ChatSidebar {
    /// No provider configured → the panel is locked. Not while a turn is running: the owner must
    /// still see the transcript and the stop button of that turn.
    fn panel_locked(&self) -> bool {
        !self.llm.is_configured() && !self.busy
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let configured = !self.panel_locked();
        let tip =|text: &'static str| move |window: &mut Window, cx: &mut App| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx);
        h_flex()
            .flex_none()
            .items_center()
            .gap(space::SM)
            .child(button_icon("chat", icon::LG))
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child("AI Assistant"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(text_size::micro()))
                    .text_color(tk.text_tertiary)
                    .when(configured, |d| d.child(self.llm.model.clone())),
            )
            .when(configured, |d| d.child(
                ui_button("chat-new", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                    .child(button_icon("plus", icon::LG))
                    .tooltip(tip("New chat"))
                    .on_click(cx.listener(|this, _, _, cx| this.new_conversation(cx))),
            )
            .child(
                ui_button("chat-history", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                    .when(self.view == PanelView::History, |d| d.text_color(tk.accent_text).bg(tk.fill_secondary))
                    .child(button_icon("clock", icon::LG))
                    .when(self.view != PanelView::History, |d| d.tooltip(tip("Chat history")))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_view(PanelView::History, cx))),
            ))
            .child(
                ui_button("chat-settings", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                    .child(button_icon("settings", icon::LG))
                    .tooltip(tip("AI settings"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenAiSettings))),
            )
            .child(
                ui_button("chat-close", ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                    .child(button_icon("close", icon::LG))
                    .tooltip(tip("Close (Ctrl+L)"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseChat))),
            )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let chip = |id: ElementId, text: &'static str| {
            div()
                .id(id)
                .px(space::MD)
                .py(space::SM)
                .rounded(px(radius::MD))
                .border_1()
                .border_color(tk.border)
                .text_size(px(text_size::caption()))
                .cursor_pointer()
                .hover(|s| s.bg(tk.hover))
                .child(text)
        };
        let chips = SUGGESTIONS.iter().enumerate().map(|(i, text)| chip(("chat-suggestion", i).into(), text).on_click(cx.listener(move |this, _, window, cx| this.draft_prompt(text, window, cx))));
        v_flex()
            .gap(space::MD)
            .child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(
                "AI can read, create, edit and run requests in this workspace. Your questions, images and any request / response content it reads are sent to the AI provider you configured.",
            ))
            .children(chips)
            .child(chip("chat-from-curl".into(), "Write a request from cURL or description").on_click(cx.listener(|this, _, window, cx| this.quick_action(super::QuickAction::FromCurl, window, cx))))
    }
}

impl ChatSidebar {
    /// "Delete <path>?" and what that means, while a turn waits for the owner's answer.
    fn render_delete_question(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (question, _) = self.pending_delete.as_ref()?;
        let actions = h_flex()
            .gap(space::SM)
            .child(ui_button("chat-delete-no", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Deny").on_click(cx.listener(|this, _, _, cx| this.answer_delete(false, cx))))
            .child(ui_button("chat-delete-yes", ButtonVariant::Danger, ButtonSize::Sm, false, false, cx).child(button_icon("trash", icon::SM)).child("Allow delete").on_click(cx.listener(|this, _, _, cx| this.answer_delete(true, cx))));
        let below = v_flex().gap(space::MD).child(summary_rows(&texts_of(&question.summary), cx)).child(actions);
        Some(ui_feedback(Tone::Warning, Some("AI wants to delete".into()), format!("{} in project {}", question.action, self.project_label(cx)), Some(below.into_any_element()), cx).flex_none())
    }
}

impl Render for ChatSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let entries: Vec<AnyElement> = (0..self.conversation.entries.len()).map(|i| self.render_entry(i, &self.conversation.entries[i], cx)).collect();
        let list = v_flex()
            .id("chat-messages")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap(space::MD)
            .pr(space::XS)
            .when(self.conversation.entries.is_empty(), |d| d.child(self.render_empty(cx)))
            .children(entries)
            .when(self.busy, |d| d.child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child("Working…")));
        // Scrollbar on the non-scrolling parent so the thumb stays put while the list scrolls.
        let messages = div().relative().flex_1().min_h_0().child(list).vertical_scrollbar(&self.scroll);
        v_flex()
            .size_full()
            .gap(space::MD)
            .p(space::LG)
            .bg(tk.canvas)
            .border_l_1()
            .border_color(tk.border)
            .child(self.render_header(cx))
            .map(|d| match self.view {
                // No provider yet: the whole panel is locked (empty state + disabled composer).
                _ if self.panel_locked() => d.child(self.render_locked_state(cx)).child(self.render_locked_composer(cx)),
                PanelView::Chat => d.child(messages).children(self.render_delete_question(cx)).children(self.render_review_bar(cx)).children(self.render_project_bar(cx)).child(self.render_composer(window, cx)),
                PanelView::History => d.child(div().id("chat-history-list").flex_1().min_h_0().overflow_y_scrollbar().child(self.render_history_view(cx))),
            })
    }
}
