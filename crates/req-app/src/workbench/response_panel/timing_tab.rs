//! Timing tab: waiting for the answer and downloading it as one bar, the redirect chain and the
//! sizes. DNS and TLS times are not available from the HTTP client.

use super::super::response_state::ResponsePanel;
use super::status_bar::status_tone;
use super::{fmt_size, note};
use crate::design_tokens::{radius, space, tokens};
use crate::ui::ui_badges::ui_badge;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

fn fact(label: &str, value: String, cx: &App) -> Div {
    h_flex().gap(space::MD).child(div().flex_none().w(relative(0.6)).max_w(px(220.)).text_color(tokens(cx).text_secondary).child(label.to_string())).child(value)
}

impl ResponsePanel {
    pub(super) fn render_timing(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let Some(data) = self.shown.as_ref().map(|s| &s.data) else { return div() };
        let download = data.elapsed_ms.saturating_sub(data.ttfb_ms);
        let share = data.ttfb_ms as f32 / data.elapsed_ms.max(1) as f32;
        let bar = h_flex()
            .h(px(10.))
            .w_full()
            .max_w(px(520.))
            .overflow_hidden()
            .rounded(px(radius::MD))
            .bg(tk.success)
            .child(div().h_full().w(relative(share.clamp(0., 1.))).bg(tk.fb_blue));
        let hops = data
            .redirects
            .iter()
            .map(|hop| (hop.status, hop.url.clone()))
            .chain([(data.status, data.final_url.clone())])
            .map(|(status, url)| h_flex().items_start().gap(space::MD).child(ui_badge(status.to_string(), status_tone(status), cx)).child(div().flex_1().min_w_0().child(url)));
        let body_size = match data.wire_bytes {
            Some(wire) => format!("{} ({} compressed)", fmt_size(data.body_len()), fmt_size(wire)),
            None => fmt_size(data.body_len()),
        };
        let content = v_flex()
            .id("response-timing")
            .size_full()
            .overflow_y_scroll()
            .gap(space::SM)
            .child(bar)
            .child(fact("First byte (DNS, connect, TLS, server)", format!("{} ms", data.ttfb_ms), cx))
            .child(fact("Download", format!("{download} ms"), cx))
            .child(fact("Total", format!("{} ms", data.elapsed_ms), cx))
            .child(fact("HTTP version", data.http_version.clone(), cx))
            .child(fact("Headers size", fmt_size(data.header_bytes), cx))
            .child(fact("Body size", body_size, cx))
            .child(div().pt(space::SM).child(note(if data.redirects.is_empty() { "No redirects" } else { "Redirect chain" }, cx)))
            .children(hops);
        v_flex().size_full().child(content)
    }
}
