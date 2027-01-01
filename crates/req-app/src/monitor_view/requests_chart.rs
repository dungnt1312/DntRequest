//! Requests per bucket: bars stacked by caller, with their legend. `latency_chart` holds the card.

use super::monitor_format::{CALLERS, caller_colors, clock, month_day};
use super::Range;
use crate::design_tokens::{DOT, space, text_size, tokens};
use crate::ui::ui_chart::{StackedBar, stacked_bar_chart};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::request_log_stats::Bucket;

/// Height of the bars.
pub const CHART_H: f32 = 92.;

pub fn time_label(range: Range, at_ms: u64) -> String {
    match range {
        Range::Week => month_day(at_ms),
        Range::Custom(..) if range.bars().0 > 3_600_000 => month_day(at_ms),
        _ => clock(at_ms),
    }
}

/// When a bucket starts, for its tooltip.
pub fn bucket_time(range: Range, at_ms: u64) -> String {
    if matches!(range, Range::Week | Range::Custom(..)) { format!("{} {}", month_day(at_ms), clock(at_ms)) } else { clock(at_ms) }
}

pub fn legend(entries: impl Iterator<Item = (&'static str, Hsla)>, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex().flex_wrap().gap(space::MD).children(entries.map(|(name, color)| {
        h_flex()
            .gap(space::XS)
            .items_center()
            .text_size(px(text_size::micro()))
            .text_color(tk.text_secondary)
            .child(div().flex_none().size(px(DOT)).rounded(px(2.)).bg(color))
            .child(name)
    }))
}

/// The legend and the chart.
pub fn requests_chart(buckets: &[Bucket], range: Range, cx: &App) -> (Div, Div) {
    let bars = buckets
        .iter()
        .map(|b| {
            let values = vec![b.user, b.chat, b.mcp, b.schedule];
            let parts: Vec<String> = CALLERS.iter().zip(&values).filter(|(_, v)| **v > 0).map(|((_, name), v)| format!("{name} {v}")).collect();
            let what = if parts.is_empty() { "no requests".to_string() } else { parts.join(", ") };
            StackedBar { values, tooltip: format!("{}: {what}", bucket_time(range, b.at_ms)).into() }
        })
        .collect();
    // Six labels, evenly spaced.
    let step = (buckets.len() / 6).max(1);
    let labels = buckets.iter().enumerate().step_by(step).map(|(i, b)| (i, time_label(range, b.at_ms))).collect();
    let legend = legend(CALLERS.iter().map(|(_, name)| *name).zip(caller_colors(cx)), cx);
    (legend, stacked_bar_chart("requests-chart", bars, &caller_colors(cx), labels, CHART_H, cx))
}
