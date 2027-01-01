//! What the tabs of the settings of collections and folders are made of: a page that scrolls, its sections, and tables
//! whose fields line up with the column titles and both edges.

use crate::design_tokens::{TABLE_HEAD_H, control, radius, space, text_size, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::ui_text_field;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Between the sections of a page.
const SECTION_GAP: f32 = 28.;
/// A line of a table: a field with room above and below.
pub(super) const LINE_H: f32 = 36.;
pub(super) const CHECK_W: f32 = 20.;
pub(super) const TYPE_W: f32 = 118.;
/// The last column: one button.
pub(super) const TOOL_W: f32 = control::MD;

/// How wide a page gets at most, without its padding.
pub(super) const PAGE_W: f32 = 860.;
pub(super) const WIDE_PAGE_W: f32 = 1000.;
pub(super) const ROWS_PAGE_W: f32 = 760.;

pub(super) fn page(id: &'static str, width: f32, sections: Vec<AnyElement>) -> Stateful<Div> {
    let column = v_flex().w_full().max_w(px(width + 2. * f32::from(space::XL))).p(space::XL).gap(px(SECTION_GAP)).children(sections);
    div().id(id).size_full().overflow_y_scroll().child(column)
}

pub(super) fn caption(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().text_size(px(text_size::caption())).line_height(px(text_size::scaled(16.))).text_color(color).child(text.into())
}

pub(super) fn heading(title: impl Into<SharedString>, cx: &App) -> Div {
    div().min_w_0().truncate().text_size(px(text_size::headline())).font_weight(FontWeight::SEMIBOLD).text_color(tokens(cx).text).child(title.into())
}

/// A title with its note; what belongs to it is added.
pub(super) fn section(title: &'static str, note: impl Into<SharedString>, cx: &App) -> Div {
    v_flex().flex_none().w_full().gap(space::MD).child(v_flex().gap(space::XXS).child(heading(title, cx)).child(caption(note, tokens(cx).text_secondary)))
}

#[derive(Clone, Copy)]
pub(super) enum Col {
    Fixed(f32),
    /// Of what the fixed ones leave.
    Share(f32),
}

pub(super) fn cell(col: Col) -> Div {
    match col {
        Col::Fixed(width) => div().flex_none().w(px(width)),
        Col::Share(share) => div().flex_basis(px(0.)).flex_grow(share).flex_shrink(1.).min_w_0(),
    }
}

pub(super) fn table_head(columns: Vec<(SharedString, Col)>, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .flex_none()
        .w_full()
        .h(px(TABLE_HEAD_H))
        .items_center()
        .gap(space::LG)
        .border_b_1()
        .border_color(tk.border)
        .text_size(px(text_size::micro()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tk.text_secondary)
        .children(columns.into_iter().map(|(text, col)| cell(col).truncate().child(text)))
}

/// A line that is only read, with a hairline below.
pub(super) fn table_line(cx: &App) -> Div {
    h_flex().flex_none().w_full().min_h(px(LINE_H)).items_center().gap(space::LG).border_b_1().border_color(tokens(cx).fill_secondary)
}

pub(super) fn mono<E: Styled>(element: E, cx: &App) -> E {
    element.font_family(cx.theme().mono_font_family.clone())
}

/// Between the last button inside a field and the field's right edge.
const TOOLS_INSET: f32 = 3.;
/// What the text field keeps free itself.
const FIELD_INSET: f32 = 12.;

/// A name or a value. `tools`: buttons inside it at its right.
pub(super) fn text_cell(input: &Entity<InputState>, tools: Option<Div>, cx: &App) -> Input {
    let field = Input::new(input);
    let field = match tools {
        Some(tools) => ui_text_field(field.suffix(tools.mr(px(TOOLS_INSET - FIELD_INSET))), ButtonSize::Md, cx),
        None => ui_text_field(field, ButtonSize::Md, cx),
    };
    mono(field, cx)
}

/// Looks like a field and is none.
pub(super) fn read_cell(text: impl Into<SharedString>, color: Hsla, tools: Option<Div>, cx: &App) -> Div {
    let has_tools = tools.is_some();
    h_flex()
        .w_full()
        .h(px(control::MD))
        .items_center()
        .px(space::MD)
        .when(has_tools, |d| d.pr(px(TOOLS_INSET)))
        .rounded(px(radius::MD))
        .bg(tokens(cx).fill_secondary)
        .text_color(color)
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
        .children(tools)
}

/// A question or a note in a box of its own, under what it is about.
pub(super) fn question(text: impl Into<SharedString>, buttons: Vec<Stateful<Div>>, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .flex_none()
        .flex_wrap()
        .justify_end()
        .gap(space::MD)
        .items_center()
        .p(space::MD)
        .rounded(px(radius::MD))
        .bg(tk.fill_secondary)
        .child(div().flex_1().min_w(px(180.)).text_color(tk.warning).child(text.into()))
        .children(buttons)
}