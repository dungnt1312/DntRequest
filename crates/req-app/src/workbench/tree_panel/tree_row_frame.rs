//! The look every tree row shares, in the sidebar and in the folder picker of the save dialog.

use crate::design_tokens::{ROW_H, folder_color, icon, radius, space, tokens};
use crate::ui::ui_button::button_icon;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// One more level of nesting.
const INDENT: f32 = 14.;

/// Where a row of this depth begins.
pub(crate) fn row_indent(depth: usize) -> Pixels {
    px(8. + depth as f32 * INDENT)
}

/// An empty row; `fill` marks a chosen one, and stays under the pointer.
pub(crate) fn tree_row_frame(id: impl Into<ElementId>, depth: usize, fill: Option<Hsla>, cx: &App) -> Stateful<Div> {
    let tk = tokens(cx);
    h_flex()
        .id(id)
        .relative()
        .min_h(px(ROW_H))
        .flex_none()
        .items_center()
        .gap(space::SM)
        .pl(row_indent(depth))
        .pr(space::XS)
        .rounded(px(radius::MD))
        .cursor_pointer()
        .map(|d| match fill {
            Some(fill) => d.bg(fill),
            None => d.hover(|s| s.bg(tk.hover)),
        })
}

/// The arrow in front of a folder.
pub(crate) fn fold_arrow(expanded: bool, cx: &App) -> Div {
    div().flex_none().text_color(tokens(cx).text_secondary).child(button_icon(if expanded { "chevron-down" } else { "chevron-right" }, icon::SM))
}

/// What a folder or collection looks like in a row; `color`: the name of the one the user gave it.
pub(crate) fn folder_icon(open: bool, color: Option<&str>, cx: &App) -> Div {
    let color = color.and_then(folder_color).unwrap_or(tokens(cx).text_secondary);
    div().flex_none().text_color(color).child(button_icon(if open { "folder-open" } else { "folder" }, icon::MD))
}
