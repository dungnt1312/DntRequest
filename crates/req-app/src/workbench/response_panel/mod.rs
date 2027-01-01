//! Lower half of a request tab. `Workbench` draws the states without a response; with one (or
//! before the first send) the tab's `ResponsePanel` draws itself: status line, meta tabs, views.

mod ask_ai_button;
mod body_hex;
mod body_preview;
mod body_pretty;
mod body_raw;
mod body_tree;
mod cookies_tab;
pub(super) mod diff_view;
pub(super) mod example_form;
pub(super) mod example_list;
mod example_view;
mod filter_bar;
mod headers_tab;
pub(super) mod history_view;
mod hooks_tab;
pub(crate) use hooks_tab::{HookOutput, HooksOfSend, ShowSentRequests};
mod response_actions_menu;
pub(crate) use response_actions_menu::CopyAs;
mod sent_tab;
mod status_bar;
mod stream_view;
pub(crate) use stream_view::StreamPane;
mod tab_row;
mod tests_tab;
pub(super) use tests_tab::test_rows;
mod timing_tab;
mod view_controls;

use super::Workbench;
use super::request_tab::{RequestTab, ResponseState};
use super::response_state::{Aside, MetaTab, ResponsePanel};
use crate::app_commands::{CommandId, shortcut};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_badges::Tone;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

pub(crate) fn fmt_size(bytes: usize) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.),
        _ => format!("{:.2} MB", bytes as f64 / 1_048_576.),
    }
}

/// Muted one-line text for the empty places.
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(text.into())
}

/// Mono font of the code views, for the virtual lists.
pub(crate) fn mono(div: Div, cx: &App) -> Div {
    div.font_family(cx.theme().mono_font_family.clone()).text_size(px(text_size::caption()))
}

/// Height of one row of the virtual text, tree and diff lists.
pub(crate) fn row_height() -> Pixels {
    px(text_size::scaled(20.))
}

impl ResponsePanel {
    fn render_empty(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let saved = self.request_path(cx).is_some();
        let earlier = saved.then(|| {
            let button = |id: &'static str, sign: &'static str, text: &'static str| ui_button(id, ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon(sign, icon::SM)).child(text);
            let (history, examples) = (button("response-empty-history", "clock", "History"), button("response-empty-examples", "file-text", "Examples"));
            h_flex().gap(space::MD).child(history.on_click(cx.listener(|this, _, _, cx| this.open_history(cx)))).child(examples.on_click(cx.listener(|this, _, _, cx| this.open_examples(cx))))
        });
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(space::MD)
            .text_color(tk.text_tertiary)
            .child(format!("Press {} to send and see the response.", shortcut(CommandId::SendRequest).unwrap_or_default()))
            .children(earlier)
    }

    fn render_meta(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.meta {
            MetaTab::Body => self.render_body(cx).into_any_element(),
            MetaTab::Headers => self.render_headers(cx).into_any_element(),
            MetaTab::Cookies => self.render_cookies(cx).into_any_element(),
            MetaTab::Timing => self.render_timing(cx).into_any_element(),
            MetaTab::Tests => self.render_tests(cx).into_any_element(),
            MetaTab::Hooks => div().id("response-hooks").size_full().overflow_y_scroll().child(self.hooks.clone()).into_any_element(),
            MetaTab::Sent => self.render_sent(cx).into_any_element(),
        }
    }

    fn render_body(&self, cx: &mut Context<Self>) -> Div {
        if let Some(pane) = &self.stream {
            return self.render_stream(pane, cx);
        }
        let content = match (&self.shown, self.analyzed()) {
            (Some(shown), None) => {
                let why = shown.body.as_ref().err().cloned().unwrap_or_default();
                ui_feedback(Tone::Danger, Some("Couldn't read the body".into()), why, None, cx).into_any_element()
            }
            (_, Some(body)) => self.render_body_view(&body, cx),
            (None, None) => div().into_any_element(),
        };
        div().size_full().child(content)
    }
}

impl Render for ResponsePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = v_flex().size_full().gap(space::MD);
        let root = match &self.aside {
            Some(Aside::History(history)) => root.child(self.render_history(history, cx)),
            Some(Aside::Examples(list)) => root.child(self.render_examples(list, cx)),
            Some(Aside::Example(example)) => root.child(self.render_example(example, cx)),
            None if self.shown.is_none() && self.stream.as_ref().is_some_and(StreamPane::opened) => root.child(self.render_body(cx)),
            None if self.shown.is_none() => root.child(self.render_empty(cx)),
            None => root
                .child(self.render_status_bar(cx))
                .children(self.render_example_form(cx))
                .child(self.render_tab_row(cx))
                .child(div().flex_1().min_h_0().child(self.render_meta(cx))),
        };
        root.children(self.menu.as_ref().map(|(menu, _)| h_flex().child(menu.clone())))
    }
}

impl Workbench {
    pub(crate) fn render_response(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let id = tab.id;
        let width = self.pane_widths().1 - 2. * f32::from(space::LG);
        tab.response_panel.update(cx, |panel, cx| {
            panel.width = width;
            panel.hooks.update(cx, |hooks, cx| hooks.set_width(width, cx));
        });
        let warning = (!tab.unresolved.is_empty() && !matches!(tab.response, ResponseState::Empty)).then(|| {
            ui_feedback(Tone::Warning, None, format!("Variables without a value in the selected environment: {}. The request is still sent with the literal {{{{name}}}}.", tab.unresolved.join(", ")), None, cx)
        });
        let live = matches!(tab.response, ResponseState::Sending).then(|| self.render_live_stream(id, &tab.response_panel, cx)).flatten();
        let body = match &tab.response {
            ResponseState::Sending if live.is_some() => div().size_full().children(live).into_any_element(),
            ResponseState::Sending => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(space::MD)
                .text_color(tk.text_secondary)
                .child("Sending…")
                .child(ui_button("response-cancel", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("stop", icon::SM)).child("Cancel").on_click(cx.listener(move |this, _, _, cx| this.cancel_send(id, cx))))
                .into_any_element(),
            ResponseState::Failed { error, .. } => v_flex()
                .size_full()
                .gap(space::MD)
                .child(ui_feedback(Tone::Danger, Some("Couldn't send".into()), error.clone(), None, cx))
                .child(h_flex().child(self.render_fix_with_ai(cx)))
                .children(self.render_hooks_that_ran(&tab.response_panel, cx))
                .into_any_element(),
            ResponseState::Empty | ResponseState::Done => tab.response_panel.clone().into_any_element(),
            ResponseState::Blocked { reason, add_host } => self.render_blocked_send(id, reason, add_host.as_ref(), &tab.response_panel, cx).into_any_element(),
            ResponseState::Denied(reason) => self.render_denied_send(reason, cx).into_any_element(),
        };
        v_flex().size_full().gap(space::MD).p(space::LG).children(warning).child(div().flex_1().min_h_0().child(body))
    }
}
