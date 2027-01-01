//! Line chart of one or more series over the same steps, drawn on a canvas. A step without a value
//! breaks its line. The exact numbers show on hover when tooltips are given.

use super::ui_chart::{SeriesPoint, bounds, frame};
use crate::design_tokens::tokens;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

/// Up to this many steps every value gets a dot.
const DOTTED: usize = 40;

pub struct Line {
    pub values: Vec<Option<f64>>,
    pub color: Hsla,
}

/// Fills its parent. `labels` stand at both ends; `tooltips` are one per step, or none.
pub fn lines_chart(id: &'static str, labels: (String, String), lines: Vec<Line>, tooltips: Vec<SharedString>, cx: &App) -> Div {
    let tk = tokens(cx);
    let (low, high) = bounds(lines.iter().flat_map(|line| line.values.iter().flatten().copied()));
    let drawing = canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let inset = px(3.);
            let (width, height) = (area.size.width - inset * 2., area.size.height - inset * 2.);
            for Line { values, color } in &lines {
                let step = values.len().saturating_sub(1).max(1) as f32;
                let at = |i: usize, v: f64| point(area.origin.x + inset + width * (i as f32 / step), area.origin.y + inset + height * (1. - ((v - low) / (high - low)) as f32));
                let mut path = PathBuilder::stroke(px(2.));
                let mut drawing = false;
                for (i, value) in values.iter().enumerate() {
                    match value {
                        Some(v) if drawing => path.line_to(at(i, *v)),
                        Some(v) => path.move_to(at(i, *v)),
                        None => {}
                    }
                    drawing = value.is_some();
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, *color);
                }
                for (i, v) in values.iter().enumerate().filter_map(|(i, v)| v.map(|v| (i, v))) {
                    // A value between two gaps is no line, only a dot.
                    let alone = !(i > 0 && values[i - 1].is_some()) && !values.get(i + 1).is_some_and(Option::is_some);
                    if values.len() <= DOTTED || alone {
                        let dot = Bounds::centered_at(at(i, v), size(px(5.), px(5.)));
                        window.paint_quad(fill(dot, *color).corner_radii(px(2.5)));
                    }
                }
            }
        },
    )
    .size_full();
    let hover = tooltips.into_iter().enumerate().map(|(index, tooltip)| {
        div().id((id, index)).flex_1().min_w_0().h_full().hover(|s| s.bg(tk.hover)).tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
    });
    frame((low, high), labels, div().relative().child(drawing).child(h_flex().absolute().inset_0().children(hover)), cx)
}

/// One line through the values, left to right in the order given. Fills its parent.
pub fn line_chart(id: &'static str, points: Vec<SeriesPoint>, color: Hsla, cx: &App) -> Div {
    let labels = super::ui_chart::end_labels(&points);
    lines_chart(id, labels, vec![Line { values: points.into_iter().map(|(_, y)| Some(y)).collect(), color }], Vec::new(), cx)
}
