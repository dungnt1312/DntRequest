//! App layout standard shared by every page, so screens read as one product:
//! - `page_header`: one title row per page (title 20/bold, muted one-line subtitle, trailing
//!   controls). The root renders it for plain pages; pages with a richer header call it themselves.
//! - `ui_card`: the one bordered container (radius LG, 1px line, 14px padding, `surface`).
//! - `section_title`: heading inside a card or above a block (14/semibold + muted caption note).
//! - `toggle_button`: an on/off filter (selected = accent fill, else secondary). One of several is `ui_toolbar::segment`.
//! - `SCROLL_GUTTER`: right padding every scrolling list keeps free so the always-visible
//!   scrollbar thumb never covers the last column.

use super::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::design_tokens::{control, radius, space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

/// Space kept free on the right of a scrolling area for the scrollbar thumb.
pub const SCROLL_GUTTER: f32 = 12.;

/// Title row of a page. Add trailing controls with `.child(..)`; the row wraps when narrow.
pub fn page_header(title: impl Into<SharedString>, subtitle: Option<SharedString>, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap_x(space::LG)
        .gap_y(space::SM)
        .min_h(px(control::MD))
        .child(div().flex_none().text_size(px(text_size::title())).line_height(px(text_size::scaled(26.))).font_weight(FontWeight::BOLD).text_color(tk.text).child(title.into()))
        .child(div().flex_1().min_w(px(80.)).truncate().text_size(px(text_size::caption())).text_color(tk.text_secondary).children(subtitle))
}

/// The standard bordered card.
pub fn ui_card(cx: &App) -> Div {
    let tk = tokens(cx);
    v_flex().gap(space::MD).p(space::LG).rounded(px(radius::LG)).border_1().border_color(tk.border).bg(tk.surface)
}

/// Heading of a card / block, with an optional muted note after it.
pub fn section_title(title: impl Into<SharedString>, note: Option<SharedString>, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .flex_none()
        .items_baseline()
        .gap(space::MD)
        .child(div().flex_none().text_size(px(text_size::headline())).font_weight(FontWeight::SEMIBOLD).text_color(tk.text).child(title.into()))
        .children(note.map(|n| div().min_w_0().truncate().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(n)))
}

/// One tab of a MetaTFT-style underline tab strip (put several in an `h_flex` with a 1px bottom
/// border): plain text, the active one brighter with an accent line exactly as wide as its label. The
/// first label starts at the strip's left edge; the gap after a label belongs to its click area.
/// Add `.on_click`.
pub fn underline_tab(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, cx: &App) -> Stateful<Div> {
    let tk = tokens(cx);
    div()
        .id(id)
        .flex_none()
        .pr(space::XL)
        .whitespace_nowrap()
        .text_size(px(text_size::body()))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
        .text_color(if active { tk.text } else { tk.text_secondary })
        .cursor_pointer()
        .hover(|s| s.text_color(tk.text))
        .child(div().py(space::MD).border_b_2().border_color(if active { tk.accent_text } else { transparent_black() }).child(label.into()))
}

/// Row holding `underline_tab`s: the strip's bottom line; trailing controls go on the right.
pub fn underline_tab_strip(cx: &App) -> Div {
    h_flex().flex_none().flex_wrap().items_end().border_b_1().border_color(tokens(cx).border)
}

/// An on/off filter beside others that can be on as well. For one of several: `ui_toolbar::segment`.
pub fn toggle_button(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, cx: &App) -> Stateful<Div> {
    ui_button(id, if active { ButtonVariant::Selected } else { ButtonVariant::Secondary }, ButtonSize::Sm, false, false, cx).child(label.into())
}

/// "just now", "5 min ago", "3 hr ago", "2 d ago" for a Unix-ms time.
pub fn time_ago(ms: u64) -> String {
    let minutes = req_core::app_paths::now_ms().saturating_sub(ms) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} hr ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    }
}
