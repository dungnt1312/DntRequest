//! Inside of a "Value from response" card: the latest number with its change, the line of its
//! buckets, since when values are collected and how many responses gave none.

use super::super::monitor_format::{count, row_time};
use super::super::monitor_range::Range;
use super::super::requests_chart::time_label;
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_chart::number;
use crate::ui::ui_line_chart::line_chart;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::response_value_rule::ValueRule;
use req_core::response_value_series::ValueSeries;

/// "5 min", "1 h", "7 d".
pub fn step_label(step_ms: u64) -> String {
    match step_ms / 60_000 {
        minutes if minutes >= 1440 && minutes % 1440 == 0 => format!("{} d", minutes / 1440),
        minutes if minutes >= 60 && minutes % 60 == 0 => format!("{} h", minutes / 60),
        minutes => format!("{minutes} min"),
    }
}

fn with_unit(text: String, unit: &str) -> String {
    if unit.is_empty() { text } else { format!("{text} {unit}") }
}

fn change_text(series: &ValueSeries, unit: &str) -> String {
    match series.change() {
        None => "no earlier bucket to compare with".to_string(),
        Some(0.) => "same as the bucket before".to_string(),
        Some(change) => format!("{}{} vs. the bucket before", if change > 0. { "+" } else { "\u{2212}" }, with_unit(number(change.abs()), unit)),
    }
}

/// What was read and what gave no number, below the chart.
pub fn value_note(series: &ValueSeries, range: Range) -> String {
    let Some(since) = series.since_ms else { return "Nothing collected yet: starts with the next response.".to_string() };
    let mut parts = vec![format!("Collecting since {}", row_time(since, req_core::app_paths::now_ms()))];
    if series.responses == 0 {
        parts.push(format!("no responses {}", range.period()));
    }
    if series.missing > 0 {
        parts.push(format!("{} of {} responses had no value", count(series.missing), count(series.responses)));
    }
    if series.hidden > 0 {
        parts.push(format!("{} hidden: matches a secret", count(series.hidden)));
    }
    parts.join(" · ")
}

/// Fills its parent.
pub fn value_chart(series: &ValueSeries, rule: &ValueRule, range: Range, cx: &App) -> AnyElement {
    let tk = tokens(cx);
    let Some(latest) = series.latest() else {
        return v_flex().size_full().items_center().justify_center().text_color(tk.text_tertiary).child("No value in this range.").into_any_element();
    };
    let points = series.points.iter().map(|p| (time_label(range, p.at_ms), p.y)).collect();
    v_flex()
        .size_full()
        .gap(space::XS)
        .child(
            h_flex()
                .flex_none()
                .items_baseline()
                .gap(space::MD)
                .child(div().flex_none().text_size(px(text_size::scaled(28.))).line_height(relative(1.2)).font_weight(FontWeight::BOLD).text_color(tk.accent_text).child(with_unit(number(latest), &rule.unit)))
                .child(div().min_w_0().truncate().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(change_text(series, &rule.unit))),
        )
        .child(div().flex_1().min_h_0().child(line_chart("value-line", points, tk.fb_blue, cx)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{change_text, step_label, value_note};
    use crate::monitor_view::Range;
    use req_core::response_value_series::{ValuePoint, ValueSeries};

    #[test]
    fn the_card_says_what_was_read() {
        assert_eq!([5, 60, 90, 1440].map(|m| step_label(m * 60_000)), ["5 min", "1 h", "90 min", "1 d"]);
        let point = |y| ValuePoint { at_ms: 0, y };
        let series = ValueSeries { points: vec![point(5.), point(3.5)], responses: 40, missing: 12, hidden: 1, since_ms: Some(0), ..Default::default() };
        assert_eq!(change_text(&series, "ms"), "\u{2212}1.50 ms vs. the bucket before");
        let note = value_note(&series, Range::Day);
        assert!(note.starts_with("Collecting since ") && note.ends_with(" · 12 of 40 responses had no value · 1 hidden: matches a secret"), "{note}");
        assert!(value_note(&ValueSeries::default(), Range::Day).starts_with("Nothing collected yet"));
    }
}
