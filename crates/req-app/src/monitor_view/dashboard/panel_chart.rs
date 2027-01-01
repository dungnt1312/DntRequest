//! Draws the points of a panel as its chart kind: a big number, bars, a line or a table.

use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_chart::{SeriesPoint, number, series_bar_chart};
use crate::ui::ui_line_chart::line_chart;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::dashboard_panel_store::ChartKind;

/// Rows of a table chart that are drawn.
const TABLE_ROWS: usize = 200;

/// Fills its parent. `id` keeps the hover and scroll state of two charts apart.
pub fn panel_chart(id: &'static str, key: &str, kind: ChartKind, points: Vec<SeriesPoint>, cx: &App) -> AnyElement {
    let tk = tokens(cx);
    if points.is_empty() {
        return v_flex().size_full().items_center().justify_center().text_color(tk.text_tertiary).child("No data yet.").into_any_element();
    }
    match kind {
        ChartKind::Stat => {
            let (label, value) = points.last().cloned().unwrap_or_default();
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(div().text_size(px(text_size::scaled(40.))).line_height(relative(1.2)).font_weight(FontWeight::BOLD).text_color(tk.accent_text).child(number(value)))
                .child(div().max_w_full().truncate().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(label))
                .into_any_element()
        }
        ChartKind::Bar => series_bar_chart(id, points, tk.fb_blue, cx).into_any_element(),
        ChartKind::Line => line_chart(id, points, tk.accent_text, cx).into_any_element(),
        ChartKind::Table => v_flex()
            .id(SharedString::from(format!("{id}-{key}")))
            .size_full()
            .overflow_y_scroll()
            .text_size(px(text_size::caption()))
            .children(points.into_iter().take(TABLE_ROWS).map(|(x, y)| {
                h_flex()
                    .flex_none()
                    .justify_between()
                    .gap(space::MD)
                    .py(space::XXS)
                    .border_b_1()
                    .border_color(tk.divider)
                    .child(div().min_w_0().truncate().child(x))
                    .child(div().flex_none().child(number(y)))
            }))
            .into_any_element(),
    }
}
