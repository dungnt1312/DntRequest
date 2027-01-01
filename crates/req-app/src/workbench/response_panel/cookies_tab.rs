//! Cookies tab: every `Set-Cookie` of the response, parsed.

use super::super::response_state::ResponsePanel;
use super::note;
use crate::design_tokens::{space, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::set_cookie_header::{SetCookie, parse_set_cookie};

/// The attributes of a cookie in one line.
fn attributes(cookie: &SetCookie) -> String {
    let named = [("Domain", &cookie.domain), ("Path", &cookie.path), ("Expires", &cookie.expires), ("Max-Age", &cookie.max_age), ("SameSite", &cookie.same_site)];
    let mut parts: Vec<String> = named.into_iter().filter_map(|(name, value)| value.as_ref().map(|v| format!("{name}={v}"))).collect();
    parts.extend(cookie.secure.then(|| "Secure".to_string()));
    parts.extend(cookie.http_only.then(|| "HttpOnly".to_string()));
    parts.join(" · ")
}

impl ResponsePanel {
    pub(super) fn render_cookies(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let cookies: Vec<SetCookie> = self.shown.as_ref().map(|s| s.data.header_values("set-cookie").filter_map(parse_set_cookie).collect()).unwrap_or_default();
        if cookies.is_empty() {
            return div().child(note("The response sets no cookies.", cx));
        }
        let rows = cookies.into_iter().map(|cookie| {
            h_flex()
                .items_start()
                .gap(space::MD)
                .py(space::XS)
                .border_b_1()
                .border_color(tk.divider)
                .child(div().flex_none().w(px(180.)).font_weight(FontWeight::MEDIUM).child(cookie.name.clone()))
                .child(div().flex_1().min_w_0().child(cookie.value.clone()))
                .child(div().flex_1().min_w_0().text_color(tk.text_secondary).child(attributes(&cookie)))
        });
        v_flex().size_full().child(v_flex().id("response-cookies").flex_1().min_h_0().overflow_y_scroll().children(rows))
    }
}
