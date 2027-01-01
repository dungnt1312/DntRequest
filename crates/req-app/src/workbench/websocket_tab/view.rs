//! Draws the WebSocket tab: address line, headers and message on the left, messages on the right.

use crate::ui::ui_text_field::ui_text_field;
use super::super::response_panel::{fmt_size, mono, row_height};
use super::{Link, WebSocketView};
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use crate::monitor_view::row_time;
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use gpui_kit::component::input::{Editor, EditorState, Input};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::app_paths::now_ms;
use req_core::request_model::AuthConfig;
use req_core::websocket_messages::Direction;
use req_core::websocket_session::NO_HOOKS;

const ROW_CHARS: usize = 400;

impl WebSocketView {
    fn render_messages(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let count = match &self.link {
            Link::Session(session) => session.log().messages.len(),
            _ => 0,
        };
        let rows = uniform_list(
            "websocket-messages",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let tk = tokens(cx);
                let Link::Session(session) = &this.link else { return Vec::new() };
                let log = session.log();
                let kept = log.messages.len();
                range
                    .filter_map(|at| {
                        let message = log.messages.get(kept.checked_sub(at + 1)?)?.clone();
                        let chosen = this.chosen.as_ref() == Some(&message);
                        let (arrow, color) = if message.direction == Direction::Sent { ("↑", tk.accent_text) } else { ("↓", tk.success) };
                        let text: String = if message.binary { "(binary)".into() } else { message.text.chars().take(ROW_CHARS).map(|c| if c.is_control() { ' ' } else { c }).collect() };
                        Some(
                            h_flex()
                                .id(("websocket-message", at))
                                .w_full()
                                .h(row_height())
                                .px(space::MD)
                                .gap(space::MD)
                                .cursor_pointer()
                                .when(chosen, |d| d.bg(tk.fill_secondary))
                                .child(div().flex_none().text_color(color).child(arrow))
                                .child(div().flex_none().text_color(tk.text_tertiary).child(row_time(message.at_ms, now_ms())))
                                .child(div().flex_1().min_w_0().truncate().child(text))
                                .child(div().flex_none().text_color(tk.text_tertiary).child(fmt_size(message.bytes)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.chosen = Some(message.clone()).filter(|_| !chosen);
                                    cx.notify();
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        let list = if count == 0 { div().p(space::LG).text_color(tk.text_tertiary).child("Messages appear here, newest first.").into_any_element() } else { rows.into_any_element() };
        let detail = self.chosen.as_ref().map(|message| mono(div(), cx).id("websocket-detail").flex_none().max_h(px(200.)).overflow_y_scroll().p(space::MD).rounded(px(radius::MD)).bg(tk.fill_secondary).child(message.text.clone()));
        v_flex().size_full().gap(space::SM).child(mono(div(), cx).flex_1().min_h_0().rounded(px(radius::MD)).border_1().border_color(tk.border).overflow_hidden().child(list)).children(detail)
    }

    fn render_status(&self, cx: &mut Context<Self>) -> Div {
        let text = |text: String| div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(text);
        let row = h_flex().flex_none().min_h(px(control::SM)).gap(space::MD).items_center();
        match &self.link {
            Link::Idle => row.child(text("Not connected".into())),
            Link::Connecting(_) => row.child(text("Connecting…".into())),
            Link::Failed { message, add_host } => {
                let allow = add_host.clone().map(|host| {
                    let label = format!("Allow {host} for this collection…");
                    ui_button("websocket-allow", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(label).on_click(cx.listener(move |this, _, _, cx| this.allow_host_and_connect(host.clone(), cx)))
                });
                row.child(v_flex().w_full().gap(space::SM).child(ui_feedback(Tone::Danger, Some("No connection".into()), message.clone(), None, cx)).children(allow.map(|allow| h_flex().child(allow))))
            }
            Link::Session(session) => {
                let log = session.log();
                let badge = if log.closed.is_none() { ui_badge("Connected", Tone::Success, cx) } else { ui_badge("Closed", Tone::Neutral, cx) };
                let protocol = session.subprotocol.as_ref().map(|p| format!(" · {p}")).unwrap_or_default();
                let end = log.closed.as_ref().map(|why| format!(" · {why}")).unwrap_or_default();
                row.child(badge).child(text(format!("{} sent · {} received{protocol}{end}", log.sent, log.received))).children(session.without_hooks.then(|| text(format!("· {NO_HOOKS}"))))
            }
        }
    }
}

impl Render for WebSocketView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let open = self.is_open();
        let connecting = matches!(self.link, Link::Connecting(_));
        let caption = |text: &'static str| div().flex_none().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let frame = |editor: &Entity<EditorState>| div().rounded(px(radius::MD)).border_1().border_color(tk.border).overflow_hidden().child(Editor::new(editor).h_full().appearance(false));
        let toggle = if open || connecting {
            ui_button("websocket-disconnect", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("stop", icon::MD)).child(if open { "Disconnect" } else { "Cancel" }).on_click(cx.listener(|this, _, _, cx| this.disconnect(cx)))
        } else {
            ui_button("websocket-connect", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("send", icon::MD)).child("Connect").on_click(cx.listener(|this, _, _, cx| this.connect(cx)))
        };
        let line = h_flex()
            .flex_none()
            .gap(space::MD)
            .items_center()
            .child(ui_badge("WS", Tone::Info, cx))
            .child(div().flex_1().min_w_0().child(ui_text_field(Input::new(&self.url), ButtonSize::Md, cx)))
            .child(toggle);
        // Another kind of auth can only come from a file written by hand; it is kept and named.
        let auth = match &self.saved.auth {
            AuthConfig::Inherit | AuthConfig::None => h_flex()
                .gap(space::MD)
                .child(Switch::new("websocket-auth").checked(self.saved.auth == AuthConfig::Inherit).on_click(cx.listener(|this, on: &bool, _, cx| this.use_folder_auth(*on, cx))))
                .child(caption("Use the auth of the folder")),
            _ => h_flex().child(caption("Auth: as written in the file")),
        };
        let send = ui_button("websocket-send", ButtonVariant::Primary, ButtonSize::Md, false, !open, cx).child(button_icon("send", icon::MD)).child("Send message").when(open, |b| b.on_click(cx.listener(|this, _, _, cx| this.send_message(cx))));
        let stacked = self.stacked;
        // As high as the state on the other side, so that both frames begin at one height.
        let heading = |text: &'static str| h_flex().flex_none().h(px(control::SM)).child(caption(text));
        let left = v_flex()
            .map(|d| if stacked { d.w_full().flex_none() } else { d.w(relative(0.45)).h_full() })
            .gap(space::SM)
            .child(heading("Headers, one per line: Name: value"))
            .child(frame(&self.headers).h(px(if stacked { 64. } else { 110. })).flex_none())
            .child(auth)
            .child(h_flex().flex_none().items_center().gap(space::MD).child(caption("Subprotocols")).child(div().flex_1().min_w_0().child(ui_text_field(Input::new(&self.subprotocols), ButtonSize::Md, cx))))
            .child(caption("Message (text or JSON, {{variables}} allowed)"))
            .child(frame(&self.message).map(|d| if stacked { d.flex_none().h(px(96.)) } else { d.flex_1().min_h(px(80.)) }))
            .child(h_flex().flex_none().justify_end().child(send));
        let right = v_flex().flex_1().min_w_0().map(|d| if stacked { d.w_full().min_h(px(200.)) } else { d.h_full() }).gap(space::SM).child(self.render_status(cx)).child(div().flex_1().min_h_0().child(self.render_messages(cx)));
        v_flex().size_full().p(space::LG).gap(space::MD).child(line).child(
            h_flex().id("websocket-columns").flex_1().min_h_0().items_start().gap(space::LG).when(stacked, |d| d.flex_col().overflow_y_scroll()).child(left).child(right),
        )
    }
}
