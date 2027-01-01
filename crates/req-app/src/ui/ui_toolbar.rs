//! The quiet controls of a toolbar inside a panel: icon buttons with a tooltip, on/off icons, the "more" button that
//! opens a `ui_context_menu`, one segmented control for a choice, and the button it becomes where it does not fit.
//! All of them are reached with Tab and pressed with Enter or Space.

use super::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use super::ui_tab_overflow::text_width;
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Tooltip text for `.tooltip(..)`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn keyboard_reachable(button: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let line = tokens(cx).accent_text;
    button.border_1().border_color(transparent_black()).tab_index(0).focus_visible(move |s| s.border_color(line))
}

/// An icon button without its tooltip, for the callers whose tooltip depends on more (`ai_ready_gate`).
pub fn toolbar_icon(id: impl Into<ElementId>, icon: &'static str, size: ButtonSize, cx: &App) -> Stateful<Div> {
    keyboard_reachable(ui_icon_button(id, icon, IconButtonVariant::Ghost, size, false, false, cx), cx)
}

pub fn toolbar_button(id: impl Into<ElementId>, icon: &'static str, text: impl Into<SharedString>, size: ButtonSize, cx: &App) -> Stateful<Div> {
    toolbar_icon(id, icon, size, cx).tooltip(tip(text.into()))
}

/// An on/off setting as an icon; on is shown by the fill.
pub fn toolbar_toggle(id: impl Into<ElementId>, icon: &'static str, on: bool, text: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let tk = tokens(cx);
    let button = ui_button(id, if on { ButtonVariant::Selected } else { ButtonVariant::Ghost }, ButtonSize::Sm, true, false, cx).child(button_icon(icon, icon::LG));
    keyboard_reachable(button, cx).when(!on, |d| d.text_color(tk.text_secondary)).tooltip(tip(text.into()))
}

/// An icon that opens a menu (`ui_context_menu::open_menu` in `.on_click`). While it is `open` the tooltip is off: it
/// would cover the menu.
pub fn menu_button(id: impl Into<ElementId>, icon: &'static str, text: &'static str, open: bool, size: ButtonSize, cx: &App) -> Stateful<Div> {
    toolbar_icon(id, icon, size, cx).when(!open, |d| d.tooltip(tip(text)))
}

/// The menu of everything that has no button of its own.
pub fn more_button(id: impl Into<ElementId>, open: bool, size: ButtonSize, cx: &App) -> Stateful<Div> {
    menu_button(id, "more", "More actions", open, size, cx)
}

/// The current choice with an arrow: a segmented control that has no room.
pub fn choice_button(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let button = ui_button(id, ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).bg(tokens(cx).fill_secondary);
    keyboard_reachable(button, cx).child(label.into()).child(button_icon("chevron-down", icon::SM))
}

pub fn choice_button_width(label: &str, cx: &App) -> f32 {
    text_width(label, text_size::caption(), FontWeight::MEDIUM, cx) + f32::from(space::MD) * 2. + f32::from(space::XS) + icon::SM + 2.
}

/// The same as wide and high as a field of a table; `lead`, an icon or a dot, says what is chosen before the word does.
pub fn choice_field(id: impl Into<ElementId>, lead: impl IntoElement, label: impl Into<SharedString>, width: f32, cx: &App) -> Stateful<Div> {
    let button = ui_button(id, ButtonVariant::Ghost, ButtonSize::Md, false, false, cx).w(px(width)).px(space::MD).gap(space::SM).bg(tokens(cx).fill_secondary).text_size(px(text_size::caption())).font_weight(FontWeight::NORMAL);
    keyboard_reachable(button, cx).child(lead).child(div().flex_1().min_w_0().truncate().child(label.into())).child(button_icon("chevron-down", icon::SM))
}

/// Holds the `segment`s of one choice.
pub fn segments(cx: &App) -> Div {
    h_flex().flex_none().rounded(px(radius::MD)).bg(tokens(cx).fill_secondary)
}

/// The same where they may need several lines (forms, dialogs, the filters of a list).
pub fn wrapping_segments(parts: impl IntoIterator<Item = impl IntoElement>, cx: &App) -> Div {
    h_flex().min_w_0().child(segments(cx).flex_shrink(1.).min_w_0().flex_wrap().children(parts))
}

pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, cx: &App) -> Stateful<Div> {
    segment_frame(id, active, cx).child(label.into())
}

/// A `segment` with more than a word in it.
pub fn segment_frame(id: impl Into<ElementId>, active: bool, cx: &App) -> Stateful<Div> {
    let ink = tokens(cx).text;
    keyboard_reachable(segment_look(active, cx).id(id).cursor_pointer().when(!active, |d| d.hover(move |s| s.text_color(ink))), cx)
}

/// A state among `segment`s that is only shown, never chosen.
pub fn segment_state(label: impl Into<SharedString>, active: bool, cx: &App) -> Div {
    segment_look(active, cx).border_1().border_color(transparent_black()).child(label.into())
}

fn segment_look(active: bool, cx: &App) -> Div {
    let tk = tokens(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(control::SM))
        .px(space::MD)
        .rounded(px(radius::MD))
        .text_size(px(text_size::caption()))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .text_color(if active { tk.accent_text } else { tk.text_secondary })
        .when(active, |d| d.bg(tk.selected))
}

pub fn segments_width<'a>(labels: impl IntoIterator<Item = &'a str>, cx: &App) -> f32 {
    labels.into_iter().map(|label| text_width(label, text_size::caption(), FontWeight::MEDIUM, cx) + f32::from(space::MD) * 2. + 2.).sum()
}
