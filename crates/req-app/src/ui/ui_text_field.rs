//! The one look of text fields: filled, a 1px border that takes the accent colour on focus (nothing is drawn
//! outside it: `apply_app_theme` switches the ring of gpui-component off), and
//! exactly as high as a button of the same `ButtonSize`, so both line up on one row.

use super::ui_button::{ButtonSize, button_icon};
use crate::design_tokens::{icon, space, text_size, tokens};
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::*;

/// Dresses `input`; its width comes from the element around it.
pub fn ui_text_field(input: Input, size: ButtonSize, cx: &App) -> Input {
    let font = match size {
        ButtonSize::Sm => text_size::caption(),
        ButtonSize::Md => text_size::body(),
    };
    // `Input::h` only sizes multi-line editors: the height has to go through `Styled`.
    Styled::h(input.appearance(true), px(size.height())).px(space::MD).py(px(0.)).bg(tokens(cx).fill_secondary).text_size(px(font))
}

/// Marks a field whose text was refused: a red border, also while it has the keyboard.
pub fn ui_field_refused(field: Input, refused: bool, cx: &App) -> Input {
    // The widget paints the focus colour over any other border colour unless told not to.
    if refused { field.focus_bordered(false).border_color(tokens(cx).danger) } else { field }
}

/// The multi-line counterpart; its height comes from the rows of its state.
pub fn ui_text_area(input: Textarea, cx: &App) -> Textarea {
    input.appearance(true).bg(tokens(cx).fill_secondary).text_size(px(text_size::body()))
}

/// A text field that filters or searches: a magnifier in front of the text.
pub fn ui_search_field(input: &Entity<InputState>, size: ButtonSize, cx: &App) -> Input {
    let magnifier = div().flex_none().text_color(tokens(cx).text_tertiary).child(button_icon("search", icon::SM));
    ui_text_field(Input::new(input).prefix(magnifier), size, cx)
}
