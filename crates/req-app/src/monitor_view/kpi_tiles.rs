//! The numbers at the top, over the range and the filters: requests, error rate, latency percentiles
//! and blocked sends.

use super::monitor_format::{count, duration};
use super::Range;
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::request_log_stats::Kpis;

fn tile(label: &'static str, value: String, value_color: Hsla, note: String, cx: &App) -> Div {
    let tk = tokens(cx);
    let caption = px(text_size::caption());
    v_flex()
        .flex_1()
        .min_w(px(110.))
        .px(space::LG)
        .py(space::MD)
        .rounded(px(radius::LG))
        .border_1()
        .border_color(tk.border)
        .bg(tk.surface)
        .child(div().truncate().text_size(caption).text_color(tk.text_secondary).child(label))
        .child(div().truncate().text_size(px(text_size::title() + 4.)).line_height(relative(1.25)).font_weight(FontWeight::BOLD).text_color(value_color).child(value))
        .child(div().truncate().text_size(caption).text_color(tk.text_tertiary).child(note))
}

pub fn kpi_tiles(kpis: &Kpis, range: Range, filtered: bool, cx: &App) -> Div {
    let tk = tokens(cx);
    let tone = |bad: bool, color: Hsla| if bad { color } else { tk.text };
    let cancelled = if kpis.cancelled > 0 { format!(", {} cancelled", count(kpis.cancelled)) } else { String::new() };
    h_flex()
        .flex_none()
        .items_stretch()
        .gap(space::MD)
        // Narrow windows get a second row.
        .flex_wrap()
        .child(tile("Requests", count(kpis.requests), tk.text, if filtered { "matching the filters".to_string() } else { range.period() }, cx))
        .child(tile("Error rate", format!("{:.1}%", kpis.error_rate * 100.), tone(kpis.errors > 0, tk.danger), format!("{} failed{cancelled}", count(kpis.errors)), cx))
        .child(tile("p50 duration", duration(kpis.p50_ms), tk.text, format!("average {}", duration(kpis.avg_ms)), cx))
        .child(tile("p95 duration", duration(kpis.p95_ms), tk.text, "95% were faster".into(), cx))
        .child(tile("p99 duration", duration(kpis.p99_ms), tk.text, "99% were faster".into(), cx))
        .child(tile("Blocked", count(kpis.blocked), tone(kpis.blocked > 0, tk.warning), format!("{} denied", count(kpis.denied)), cx))
}
