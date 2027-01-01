//! The small button of a picker: icon, what is chosen (cut off when it is too long) and an arrow.

use crate::design_tokens::{PICKER_MAX_W, control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::button_icon;
use gpui_kit::component::h_flex;
use gpui_kit::*;

pub fn ui_picker_chip(id: &'static str, icon_name: &'static str, chosen: impl Into<SharedString>, badge: Option<Div>, cx: &App) -> Stateful<Div> {
    let icon = div().flex_none().text_color(tokens(cx).text_secondary).child(button_icon(icon_name, icon::SM));
    ui_picker(id, icon, chosen, badge, cx)
}

/// The same with something else in the place of the icon.
pub fn ui_picker(id: &'static str, lead: impl IntoElement, chosen: impl Into<SharedString>, badge: Option<Div>, cx: &App) -> Stateful<Div> {
    let tk = tokens(cx);
    h_flex()
        .id(id)
        .min_w_0()
        .max_w(px(PICKER_MAX_W))
        .h(px(control::SM))
        .px(space::MD)
        .gap(space::SM)
        .items_center()
        .rounded(px(radius::MD))
        .bg(tk.fill_secondary)
        .text_size(px(text_size::caption()))
        .cursor_pointer()
        .hover(|s| s.bg(tk.fill_pressed))
        .child(lead)
        .child(div().flex_1().min_w_0().truncate().child(chosen.into()))
        .children(badge)
        .child(div().flex_none().text_color(tk.text_secondary).child(button_icon("chevron-down", icon::SM)))
}