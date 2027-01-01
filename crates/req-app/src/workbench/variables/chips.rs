//! Variable chips: single-line inputs turn each `{{name}}` into an inline token (known = accent
//! tint, unknown = red underline); the body editor, which has no tokens, gets range marks.

use super::super::Workbench;
use crate::design_tokens::{radius, space, tokens};
use gpui_kit::component::input::{EditorState, InlineToken, Input, InputContent, InputState, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::variable_substitution::tokens as variable_ranges;

/// Gives `input` a token per variable. A token cannot hold the caret, so one being typed inside
/// is left as text until the caret leaves it.
pub(crate) fn decorate_input(input: &Entity<InputState>, cx: &mut App) {
    let state = input.read(cx);
    let text = state.value();
    let caret = state.cursor();
    if !text.contains("{{") && state.tokens().is_empty() {
        return;
    }
    let mut content = InputContent::new(text.clone());
    for (range, name) in variable_ranges(&text) {
        if range.start < caret && caret < range.end {
            continue;
        }
        let token = InlineToken::new(name.to_string(), text[range.clone()].to_string());
        content = match content.clone().with_token(range, token) {
            Ok(next) => next,
            Err(_) => content,
        };
    }
    // Refused only while composing text or with a selection cutting a variable: the next
    // frame tries again.
    input.update(cx, |state, cx| {
        let _ = state.set_tokens(content, cx);
    });
}

impl Workbench {
    /// A styled-by-chips single-line input with hover cards.
    pub(crate) fn var_input(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> Input {
        let vars = self.vars.clone();
        let hover = cx.entity().downgrade();
        let click = hover.clone();
        Input::new(input)
            .appearance(false)
            .token(move |context, _, cx| {
                let tk = tokens(cx);
                let known = vars.knows(context.token().id());
                div()
                    .h(context.line_height())
                    .max_w(context.available_width())
                    .px(space::XS)
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .rounded(px(radius::SM))
                    .when(known, |d| d.bg(tk.selected).text_color(tk.accent_text))
                    .when(!known, |d| d.border_b_2().border_color(tk.danger).text_color(tk.danger))
                    .when(context.is_selected(), |d| d.bg(tk.fill_pressed))
                    .child(context.token().label().clone())
            })
            .on_token_hover(move |event, window, cx| {
                let (name, bounds, over) = (event.token().id().clone(), event.bounds(), event.is_hovered());
                hover.update(cx, |this, cx| this.hover_variable(&name, bounds.bottom_left(), over, window, cx)).ok();
            })
            .on_token_click(move |event, window, cx| {
                let (name, bounds) = (event.token().id().clone(), event.bounds());
                click.update(cx, |this, cx| this.hover_variable(&name, bounds.bottom_left(), true, window, cx)).ok();
            })
    }

    /// Marks the variables of the body editor: a tint when known, a red frame when not.
    pub(crate) fn mark_body(&self, body: &Entity<EditorState>, marks: &RangeDecorationCollection, cx: &mut App) {
        let tk = tokens(cx);
        let text = body.read(cx).value();
        let found = variable_ranges(&text)
            .into_iter()
            .map(|(range, name)| {
                let (style, color) = if self.vars.knows(name) { (RangeDecorationStyle::Fill, tk.selected) } else { (RangeDecorationStyle::Frame, tk.danger) };
                RangeDecoration::new(range).with_style(style).with_color(color)
            })
            .collect();
        marks.set(found, cx);
    }

    /// Hovering the body editor has no token events: the pointer position is looked up.
    pub(crate) fn hover_body(&mut self, body: &Entity<EditorState>, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let state = body.read(cx);
        let text = state.value();
        let found = variable_ranges(&text).into_iter().find_map(|(range, name)| {
            let bounds = state.range_to_bounds(&range)?;
            bounds.contains(&position).then(|| (SharedString::from(name.to_string()), bounds))
        });
        match found {
            Some((name, bounds)) => self.hover_variable(&name, bounds.bottom_left(), true, window, cx),
            None => self.leave_variable(window, cx),
        }
    }
}
