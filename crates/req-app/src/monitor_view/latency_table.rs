//! "By request": how often each request was sent within the range and filters, how many failed and its
//! latency percentiles, the slowest p95 first. It takes the place of the log rows; a click shows the
//! rows of that request.

use super::MonitorView;
use super::monitor_format::{count, duration, method_color};
use crate::design_tokens::{ROW_H, TABLE_HEAD_H, radius, space, text_size, tokens};
use crate::ui::ui_toolbar::{segment, segments};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

const METHOD_W: f32 = 52.;
const NUMBER_W: f32 = 64.;

fn line() -> Div {
    h_flex().w_full().flex_none().items_center().gap(space::MD).px(space::MD)
}

fn number_cell(text: impl Into<SharedString>) -> Div {
    div().flex_none().w(px(NUMBER_W)).text_right().truncate().child(text.into())
}

impl MonitorView {
    pub(super) fn render_table_switch(&self, cx: &mut Context<Self>) -> Div {
        segments(cx).mr(space::MD).children([(false, "Log"), (true, "By request")].map(|(by_request, label)| {
            segment(SharedString::from(format!("monitor-table-{label}")), label, self.by_request == by_request, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.by_request = by_request;
                cx.notify();
            }))
        }))
    }

    pub(super) fn render_latency_table(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let header = line()
            .h(px(TABLE_HEAD_H))
            .border_b_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .text_size(px(text_size::micro()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.text_secondary)
            .child(div().flex_none().w(px(METHOD_W)).child("METHOD"))
            .child(div().flex_1().min_w_0().truncate().child("REQUEST"))
            .children(["SENT", "ERRORS", "P50", "P95", "P99"].map(number_cell));
        let rows = self.data.requests.iter().enumerate().map(|(index, request)| {
            let name = request.url_or_path.clone();
            line()
                .id(("latency-row", index))
                .h(px(ROW_H))
                .border_b_1()
                .border_color(tk.divider)
                .cursor_pointer()
                .hover(|s| s.bg(tk.hover))
                .text_size(px(text_size::caption()))
                .child(div().flex_none().w(px(METHOD_W)).font_weight(FontWeight::BOLD).text_size(px(text_size::micro())).text_color(method_color(&request.method, cx)).child(request.method.clone()))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(number_cell(count(request.count)).text_color(tk.text_secondary))
                .child(number_cell(format!("{:.1}%", request.error_rate() * 100.)).text_color(if request.errors > 0 { tk.danger } else { tk.text_secondary }))
                .child(number_cell(duration(request.p50_ms)).text_color(tk.text_secondary))
                .child(number_cell(duration(request.p95_ms)).font_weight(FontWeight::SEMIBOLD))
                .child(number_cell(duration(request.p99_ms)).text_color(tk.text_secondary))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.by_request = false;
                    this.filter_by_text(&name, window, cx);
                }))
        });
        let body = if self.data.requests.is_empty() {
            v_flex().flex_1().items_center().justify_center().text_color(tk.text_tertiary).child(if self.loaded { "Nothing was sent in this range with these filters." } else { "Loading…" }).into_any_element()
        } else {
            v_flex().id("latency-rows").flex_1().min_h_0().overflow_y_scroll().children(rows).into_any_element()
        };
        v_flex().flex_1().min_h(px(80.)).overflow_hidden().rounded(px(radius::LG)).border_1().border_color(tk.border).child(header).child(body)
    }
}
