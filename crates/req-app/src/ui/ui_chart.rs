//! Stacked bar chart drawn with plain elements (gpui-component's bar chart has no stacking):
//! a y-axis maximum, one column per bucket with its parts stacked bottom-up, x labels below and
//! the exact numbers on hover.

use crate::design_tokens::{text_size, tokens};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

pub struct StackedBar {
    /// One value per series colour.
    pub values: Vec<u32>,
    pub tooltip: SharedString,
}

/// `x_labels` are (bar index, text) pairs. The chart fills its parent's width; `height` is the
/// height of the bars.
pub fn stacked_bar_chart(id: &'static str, bars: Vec<StackedBar>, colors: &[Hsla], x_labels: Vec<(usize, String)>, height: f32, cx: &App) -> Div {
    let tk = tokens(cx);
    let caption = px(text_size::micro());
    let peak = bars.iter().map(|b| b.values.iter().sum::<u32>()).max().unwrap_or(0);
    let max = peak.max(1);
    let count = bars.len().max(1);
    let colors = colors.to_vec();
    let columns = bars.into_iter().enumerate().map(|(index, bar)| {
        let tooltip = bar.tooltip;
        let segments = bar.values.into_iter().zip(colors.clone()).rev().filter(|(value, _)| *value > 0).map(move |(value, color)| {
            // At least a hair, so a lone request next to a busy hour stays visible.
            div().flex_none().w_full().h(px((value as f32 / max as f32 * height).max(1.5))).bg(color)
        });
        v_flex()
            .id((id, index))
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_end()
            .px(px(1.))
            .hover(|s| s.bg(tk.hover))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .children(segments)
    });
    v_flex()
        .w_full()
        .gap(px(2.))
        .child(div().flex_none().text_size(caption).text_color(tk.text_tertiary).child(format!("max {peak}")))
        .child(h_flex().flex_none().w_full().h(px(height)).items_end().border_b_1().border_t_1().border_color(tk.divider).children(columns))
        .child(div().relative().flex_none().w_full().h(px(text_size::micro() + 4.)).text_size(caption).text_color(tk.text_tertiary).children(
            x_labels.into_iter().map(|(index, text)| div().absolute().top_0().left(relative(index as f32 / count as f32)).whitespace_nowrap().child(text)),
        ))
}

/// One labelled value of a single series.
pub type SeriesPoint = (String, f64);

/// "12", "3.5", "1.2k" for axis and value texts.
pub fn number(value: f64) -> String {
    match value.abs() {
        a if a >= 1e9 => format!("{:.1}B", value / 1e9),
        a if a >= 1e6 => format!("{:.1}M", value / 1e6),
        a if a >= 1e4 => format!("{:.1}k", value / 1e3),
        _ if value.fract() == 0. => format!("{value}"),
        _ => format!("{value:.2}"),
    }
}

/// Lowest and highest value of the axis: zero is always on it.
pub(super) fn bounds(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (low, high) = values.fold((0f64, 0f64), |(low, high), y| (low.min(y), high.max(y)));
    (low, if high > low { high } else { low + 1. })
}

/// The first and the last label.
pub(super) fn end_labels(points: &[SeriesPoint]) -> (String, String) {
    let label = |point: Option<&SeriesPoint>| point.map(|(x, _)| x.clone()).unwrap_or_default();
    (label(points.first()), label(points.last().filter(|_| points.len() > 1)))
}

pub(super) fn frame((low, high): (f64, f64), (first, last): (String, String), plot: Div, cx: &App) -> Div {
    let tk = tokens(cx);
    let caption = px(text_size::micro());
    let range = if low < 0. { format!("min {} · max {}", number(low), number(high)) } else { format!("max {}", number(high)) };
    v_flex()
        .size_full()
        .gap(px(2.))
        .text_size(caption)
        .text_color(tk.text_tertiary)
        .child(div().flex_none().child(range))
        .child(plot.flex_1().min_h_0().w_full().border_b_1().border_color(tk.divider))
        .child(h_flex().flex_none().justify_between().gap(px(8.)).child(div().min_w_0().truncate().child(first)).child(div().min_w_0().truncate().child(last)))
}

/// Bars of one series, negative values drawn as empty. Fills its parent.
pub fn series_bar_chart(id: &'static str, points: Vec<SeriesPoint>, color: Hsla, cx: &App) -> Div {
    let tk = tokens(cx);
    let axis = bounds(points.iter().map(|(_, y)| *y));
    let high = axis.1;
    // More bars than pixels help nobody.
    let skip = points.len().saturating_sub(200);
    let columns = points.iter().skip(skip).enumerate().map(|(index, (x, y))| {
        let tooltip: SharedString = format!("{x}: {}", number(*y)).into();
        v_flex()
            .id((id, index))
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_end()
            .px(px(1.))
            .hover(|s| s.bg(tk.hover))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(div().flex_none().w_full().h(relative((y.max(0.) / high) as f32)).bg(color))
    });
    frame(axis, end_labels(&points), h_flex().items_end().children(columns), cx)
}
