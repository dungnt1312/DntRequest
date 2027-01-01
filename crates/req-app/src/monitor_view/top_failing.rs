//! "Top failing requests" card: the requests with the most HTTP or network errors in the range.
//! A click filters the table to that request.

use super::MonitorView;
use super::monitor_format::method_color;
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_layout::{section_title, ui_card};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

impl MonitorView {
    pub(super) fn render_top_failing(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let caption = px(text_size::caption());
        let rows = self.data.top.iter().enumerate().map(|(index, failing)| {
            let text = failing.url_or_path.clone();
            h_flex()
                .id(("top-failing", index))
                .gap(space::SM)
                .px(space::XS)
                .h(px(22.))
                .items_center()
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(|s| s.bg(tk.hover))
                .text_size(caption)
                .child(div().flex_none().w(px(44.)).font_weight(FontWeight::BOLD).text_size(px(text_size::micro())).text_color(method_color(&failing.method, cx)).child(failing.method.clone()))
                .child(div().flex_1().min_w_0().truncate().child(failing.url_or_path.clone()))
                .child(div().flex_none().text_color(tk.danger).child(format!("{} / {}", failing.failures, failing.total)))
                .on_click(cx.listener(move |this, _, window, cx| this.filter_by_text(&text, window, cx)))
        });
        let body = if self.data.top.is_empty() {
            v_flex().child(div().text_size(caption).text_color(tk.text_tertiary).child("Nothing failed in this range."))
        } else {
            v_flex().children(rows)
        };
        ui_card(cx).flex_none().w(relative(0.34)).min_w(px(200.)).overflow_hidden().gap(space::XS).py(space::MD).child(section_title("Top failing requests", None, cx)).child(body)
    }
}
