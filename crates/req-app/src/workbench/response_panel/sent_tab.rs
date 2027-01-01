//! Sent tab: the request that went on the wire. Secrets show as `{{name}}` until the owner
//! presses "Reveal" over it (`view_controls`).

use super::super::response_state::ResponsePanel;
use super::headers_tab::header_row;
use super::{mono, note};
use crate::design_tokens::{radius, space, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

/// Longer bodies are cut on screen.
const MAX_BODY_CHARS: usize = 20_000;

impl ResponsePanel {
    pub(super) fn render_sent(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let Some(echo) = self.shown.as_ref().and_then(|s| s.echo.as_ref()) else { return div().child(note("Nothing was sent.", cx)) };
        let sent = if self.revealed { echo.revealed() } else { echo.masked() };
        let line = h_flex()
            .flex_none()
            .items_start()
            .gap(space::MD)
            .child(div().flex_none().font_weight(FontWeight::BOLD).child(sent.method.clone()))
            .child(div().flex_1().min_w_0().child(sent.url.clone()));
        let headers: Vec<_> = sent.headers.iter().enumerate().map(|(i, (name, value))| header_row("response-sent-copy", i, name, value, cx)).collect();
        let body = sent.body.as_ref().filter(|b| !b.is_empty()).map(|body| {
            let cut = body.char_indices().nth(MAX_BODY_CHARS).map(|(at, _)| at);
            let text = body[..cut.unwrap_or(body.len())].to_string();
            v_flex()
                .gap(space::XS)
                .child(note(if cut.is_some() { "Body (start only)" } else { "Body" }, cx))
                .child(mono(div(), cx).p(space::MD).rounded(px(radius::MD)).border_1().border_color(tk.border).child(text))
        });
        let explain = self.revealed.then(|| note("Real values are on screen. Copies of a single row include them.", cx));
        v_flex()
            .size_full()
            .gap(space::SM)
            .child(line)
            .children(explain)
            .child(v_flex().id("response-sent").flex_1().min_h_0().overflow_y_scroll().pr(space::LG).gap(space::SM).child(v_flex().children(headers)).children(body))
    }
}
