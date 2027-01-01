//! The tables of Settings (MCP connections, certificates): a heading line and rows on one grid. The columns are shares of
//! the width; the last one, for a button, has a fixed width.

use crate::design_tokens::{space, text_size, tokens};
use gpui_kit::component::h_flex;
use gpui_kit::*;

const HEAD_H: f32 = 26.;
const LINE_H: f32 = 36.;
/// Of the column with the button of a row.
const BUTTON_W: f32 = 36.;

/// The headings; `shares` say how the width is divided.
pub(crate) fn table_head(columns: &[(&'static str, f32)], cx: &App) -> Div {
    let tk = tokens(cx);
    let head = columns.iter().map(|(title, share)| table_cell(*share).text_size(px(text_size::micro())).font_weight(FontWeight::SEMIBOLD).text_color(tk.text_secondary).child(*title));
    h_flex().w_full().flex_none().h(px(HEAD_H)).border_b_1().border_color(tk.border).children(head).child(button_cell())
}

pub(crate) fn table_cell(share: f32) -> Div {
    // From nothing, so that only the share counts and a long text is cut.
    div().flex_grow(share).flex_shrink(1.).flex_basis(px(0.)).min_w_0().pr(space::LG).truncate()
}

pub(crate) fn button_cell() -> Div {
    h_flex().flex_none().w(px(BUTTON_W)).justify_end()
}

/// A row: cells, then the `button_cell`.
pub(crate) fn table_line(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    h_flex().id(id).w_full().flex_none().min_h(px(LINE_H)).border_b_1().border_color(tokens(cx).fill_secondary)
}
