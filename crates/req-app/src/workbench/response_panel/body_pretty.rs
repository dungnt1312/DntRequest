//! Which text or model the chosen view shows, and the text views themselves: the code editor, or
//! a virtual list for a text too large for it.

use super::super::response_state::{BodyView, ResponsePanel};
use super::{mono, note, row_height};
use crate::design_tokens::{radius, space, tokens};
use gpui_kit::component::input::Editor;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::response_body_analysis::{AnalyzedBody, BodyShape};
use req_core::response_text_lines::TextRows;
use std::sync::Arc;

/// Larger texts are not put in the editor (the app must stay responsive).
pub(super) const MAX_EDITOR_BYTES: usize = 2 * 1024 * 1024;
const WRAPPED_WIDTH: usize = 120;
const UNWRAPPED_WIDTH: usize = 2_000;

/// A virtual list of text rows. `id` must differ between siblings.
pub(super) fn text_list<V: 'static>(
    id: &'static str,
    count: usize,
    numbers: bool,
    rows: impl Fn(&V, usize) -> Option<(Option<u32>, String)> + 'static,
    cx: &mut Context<V>,
) -> UniformList {
    uniform_list(
        id,
        count,
        cx.processor(move |this: &mut V, range: std::ops::Range<usize>, _, cx| {
            let tk = tokens(cx);
            range
                .filter_map(|i| rows(this, i))
                .map(|(number, text)| {
                    h_flex()
                        .h(row_height())
                        .when(numbers, |d| d.child(div().flex_none().w(px(56.)).pr(space::MD).text_right().text_color(tk.text_tertiary).children(number.map(|n| n.to_string()))))
                        .child(div().flex_none().whitespace_nowrap().child(text))
                })
                .collect::<Vec<_>>()
        }),
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
}

/// The box around a code view.
pub(super) fn code_box(cx: &App) -> Div {
    v_flex().size_full().rounded(px(radius::MD)).border_1().border_color(tokens(cx).border).overflow_hidden()
}

impl ResponsePanel {
    fn width(&self) -> usize {
        if self.wrap { WRAPPED_WIDTH } else { UNWRAPPED_WIDTH }
    }

    /// Puts the text of the current view where it is drawn from.
    pub(crate) fn refresh_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(body) = self.analyzed() else { return };
        match self.view {
            BodyView::Tree => return self.prepare_tree(cx),
            BodyView::Preview => return self.prepare_preview(&body, cx),
            _ => {}
        }
        let (text, json): (Arc<str>, bool) = match (self.view, &self.filtered) {
            (BodyView::Raw, _) => (body.raw.clone(), body.shape == BodyShape::Json),
            (_, Some(Ok(found))) => (Arc::from(found.text.as_str()), found.tree.is_some()),
            _ => (body.pretty.clone(), body.shape == BodyShape::Json),
        };
        let large = text.len() > MAX_EDITOR_BYTES;
        self.rows = large.then(|| TextRows::new(text.clone(), self.width()));
        let (wrap, numbers) = (self.wrap, self.line_numbers);
        self.editor.update(cx, |editor, cx| {
            editor.set_highlighter(if json { "json" } else { "text" }, cx);
            editor.set_soft_wrap(wrap, window, cx);
            editor.set_line_number(numbers, window, cx);
            editor.set_value(if large { String::new() } else { text.to_string() }, window, cx);
        });
    }

    pub(crate) fn toggle_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap = !self.wrap;
        self.refresh_body(window, cx);
    }

    pub(crate) fn toggle_line_numbers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.line_numbers = !self.line_numbers;
        self.refresh_body(window, cx);
    }

    pub(super) fn render_body_view(&self, body: &AnalyzedBody, cx: &mut Context<Self>) -> AnyElement {
        match (body.shape, self.view) {
            (BodyShape::Empty, _) => note("The response has no body.", cx).into_any_element(),
            (BodyShape::Binary, _) | (BodyShape::Image(_), BodyView::Pretty | BodyView::Raw) => self.render_hex(cx),
            (_, BodyView::Tree) => self.render_tree(cx),
            (_, BodyView::Preview) => self.render_preview(body, cx),
            (_, BodyView::Raw) => self.render_raw(cx),
            (_, BodyView::Pretty) => self.render_pretty(cx),
        }
    }

    fn render_pretty(&self, cx: &mut Context<Self>) -> AnyElement {
        if matches!(&self.filtered, Some(Ok(found)) if found.matches == 0) {
            return note("No match.", cx).into_any_element();
        }
        self.render_text(cx)
    }

    pub(super) fn render_text(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.rows {
            Some(rows) => {
                let list = text_list("response-rows", rows.len(), self.line_numbers, |this: &Self, i| this.rows.as_ref()?.row(i).map(|(n, t)| (n, t.to_string())), cx);
                mono(code_box(cx), cx).p(space::SM).child(list.flex_1().min_h_0()).into_any_element()
            }
            None => div().size_full().child(Editor::new(&self.editor).h_full().readonly(true).appearance(false)).into_any_element(),
        }
    }
}
