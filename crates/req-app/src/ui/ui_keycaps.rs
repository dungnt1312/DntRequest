//! Keys drawn as key caps, and one category of the shortcut reference.

use crate::app_commands::ReferenceGroup;
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

/// One chord: a cap per key.
pub fn key_caps(parts: &[String], cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex().flex_none().gap(space::XS).children(parts.iter().map(|part| {
        div()
            .px(space::SM)
            .min_w(px(20.))
            .flex()
            .justify_center()
            .rounded(px(radius::SM))
            .border_1()
            .border_b_2()
            .border_color(tk.border_strong)
            .bg(tk.fill_secondary)
            .text_color(tk.text)
            .text_size(px(text_size::micro()))
            .font_weight(FontWeight::MEDIUM)
            .child(part.clone())
    }))
}

/// Category title, then one line per command: title left, its chords right.
pub fn reference_group(group: &ReferenceGroup, cx: &App) -> Div {
    let tk = tokens(cx);
    v_flex()
        .child(div().pb(space::XS).text_color(tk.accent_text).font_weight(FontWeight::SEMIBOLD).child(group.category.label()))
        .children(group.rows.iter().map(|row| {
            h_flex()
                .min_h(px(28.))
                .py(space::XXS)
                .gap(space::MD)
                .items_center()
                .border_b_1()
                .border_color(tk.border)
                .child(div().flex_1().min_w_0().text_color(tk.text_secondary).child(row.title.clone()))
                .child(v_flex().flex_none().items_end().gap(space::XXS).children(row.shortcuts.iter().map(|chord| key_caps(chord, cx))))
        }))
}
