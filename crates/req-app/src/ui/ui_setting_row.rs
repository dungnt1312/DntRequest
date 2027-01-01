//! The one way a setting is drawn, in the app's Settings and in the settings of a collection, folder or
//! request: what it is on the left with a muted note below, its control on the right, a hairline below.

use crate::design_tokens::{space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

/// Lowest height of a row: one control with room around it, or a label with a one-line note.
const ROW_MIN_H: f32 = 46.;
/// The text never gets narrower than this; where the control does not fit beside it, it goes below.
const TEXT_MIN_W: f32 = 180.;
const GAP_X: f32 = 24.;

/// One setting. The row wraps, so a `.child(div().w_full()..)` added to it sits below the text and the
/// control but above the hairline: the place for a warning or for why a value is not accepted.
pub fn ui_setting_row(label: impl Into<SharedString>, note: Option<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    ui_setting_row_of(v_flex().child(setting_label(label, cx)).children(note.map(|note| setting_note(note, cx))), control, cx)
}

/// The same with more than plain text on the left, made of `setting_label` and `setting_note`.
pub fn ui_setting_row_of(text: impl IntoElement, control: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .w_full()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap_x(px(GAP_X))
        .gap_y(space::SM)
        .min_h(px(ROW_MIN_H))
        .py(space::SM)
        .border_b_1()
        .border_color(tokens(cx).border)
        .child(div().flex_1().min_w(px(TEXT_MIN_W)).child(text))
        // At the right edge also where it has a line of its own.
        .child(div().flex_none().max_w_full().ml_auto().child(control))
}

/// Holds a text field that is `width` wide beside the text, and as wide as the row where it has a line of its own.
/// `row`: the width of the row.
pub fn setting_field(width: f32, row: f32) -> Div {
    let beside = TEXT_MIN_W + GAP_X + width <= row;
    div().w(px(if beside { width } else { row })).max_w_full()
}

pub fn setting_label(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(text_size::body())).line_height(px(text_size::scaled(18.))).text_color(tokens(cx).text).child(text.into())
}

pub fn setting_note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(text_size::caption())).line_height(px(text_size::scaled(16.))).text_color(tokens(cx).text_secondary).child(text.into())
}

/// Settings that belong together, under a small muted heading. The last row has no hairline: it lies in
/// the one pixel that is cut off.
pub fn ui_setting_group(title: Option<&'static str>, rows: Vec<AnyElement>, cx: &App) -> Div {
    let title = title.map(|title| setting_note(title, cx).font_weight(FontWeight::SEMIBOLD));
    v_flex().w_full().flex_none().children(title).child(div().w_full().flex_none().overflow_hidden().child(v_flex().w_full().mb(px(-1.)).children(rows)))
}
