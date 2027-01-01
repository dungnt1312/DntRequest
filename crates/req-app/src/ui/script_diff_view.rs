//! Text that nobody vouches for, line by line: a script that waits for a yes, or what a script printed. It only draws
//! `req_core::script_review_text`, where everything that could mislead is a visible mark already. Long lines go on in the
//! next row, so nothing is ever at the side. It says when its last row was really on screen.

use super::ui_layout::SCROLL_GUTTER;
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::script_review_text::{SafeLine, rows_of};
use req_core::text_diff::DiffKind;

/// Rows on screen at once; the others scroll inside.
const MAX_ROWS: usize = 14;
const NUMBER_W: f32 = 40.;
const MARK_W: f32 = 14.;

/// The last row was on screen.
pub(crate) struct ReadToEnd;

impl EventEmitter<ReadToEnd> for ScriptDiffView {}

pub(crate) struct ScriptDiffView {
    lines: Vec<SafeLine>,
    /// The lines broken into rows of so many letters.
    rows: (usize, Vec<SafeLine>),
    /// Room for the whole view, told by its host before it is drawn.
    width: f32,
    scroll: UniformListScrollHandle,
    read: bool,
}

/// The first row of the next page after `first`, which shows the last row of this one again.
fn next_page(first: usize, rows: usize) -> usize {
    (first + MAX_ROWS - 1).min(rows.saturating_sub(1))
}

impl ScriptDiffView {
    pub fn new(lines: Vec<SafeLine>) -> Self {
        Self { lines, rows: (0, Vec::new()), width: 0., scroll: UniformListScrollHandle::new(), read: false }
    }

    /// Another text, which nobody has read yet.
    pub fn set_lines(&mut self, lines: Vec<SafeLine>, cx: &mut Context<Self>) {
        *self = Self { width: self.width, ..Self::new(lines) };
        cx.notify();
    }

    pub fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    /// For the keyboard: one page on.
    pub fn page(&mut self, cx: &mut Context<Self>) {
        let first = self.scroll.0.borrow().base_handle.top_item();
        let row = row_height();
        let first = first.max((-f32::from(self.scroll.0.borrow().base_handle.offset().y) / f32::from(row)).round() as usize);
        self.scroll.scroll_to_item_strict(next_page(first, self.rows.1.len()), ScrollStrategy::Top);
        cx.notify();
    }

    fn note_end(&mut self, cx: &mut Context<Self>) {
        if !self.read {
            self.read = true;
            cx.emit(ReadToEnd);
            cx.notify();
        }
    }

    fn fit(&mut self, cx: &App) {
        let system = cx.text_system();
        let size = px(text_size::caption());
        let letter = system.ch_advance(system.resolve_font(&font(cx.theme().mono_font_family.clone())), size).unwrap_or(size);
        let room = self.width - NUMBER_W - MARK_W - f32::from(space::MD) * 2. - SCROLL_GUTTER;
        // One less than would fit: letters of other fonts are not exactly as wide.
        let columns = ((room / f32::from(letter)) as usize).saturating_sub(1).max(12);
        if self.rows.0 != columns {
            self.rows = (columns, rows_of(&self.lines, columns));
        }
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let Some(line) = self.rows.1.get(index) else { return div() };
        let (mark, color) = match line.kind {
            DiffKind::Same => (" ", tk.text),
            DiffKind::Added => ("+", tk.success),
            DiffKind::Removed => ("-", tk.danger),
        };
        let last = index + 1 == self.rows.1.len() && !self.read;
        let view = cx.weak_entity();
        // Counts only when nothing around it, such as a list that is scrolled, hides it.
        let end = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            if window.content_mask().bounds.contains(&bounds.center()) {
                window.defer(cx, move |_, cx| {
                    view.update(cx, |this, cx| this.note_end(cx)).ok();
                });
            }
        };
        h_flex()
            .relative()
            .h(row_height())
            .w_full()
            .overflow_hidden()
            .px(space::MD)
            .text_color(color)
            .when(line.kind != DiffKind::Same, |d| d.bg(tk.fill_secondary))
            .child(div().flex_none().w(px(NUMBER_W)).text_color(tk.text_tertiary).children(line.number.map(|number| number.to_string())))
            .child(div().flex_none().w(px(MARK_W)).child(mark))
            .children(line.pieces.iter().map(|piece| div().flex_none().whitespace_nowrap().when(piece.odd, |d| d.text_color(tk.danger).font_weight(FontWeight::BOLD)).child(piece.text.clone())))
            .when(last, |d| d.child(canvas(end, |_, _, _, _| {}).absolute().inset_0()))
    }
}

fn row_height() -> Pixels {
    px(text_size::scaled(20.))
}

impl Render for ScriptDiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit(cx);
        let tk = tokens(cx);
        let count = self.rows.1.len();
        let list = uniform_list("script-rows", count, cx.processor(|this, range: std::ops::Range<usize>, _, cx| range.map(|index| this.render_row(index, cx)).collect::<Vec<_>>())).track_scroll(&self.scroll).size_full();
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(row_height() * count.clamp(1, MAX_ROWS) as f32 + px(2.))
            .overflow_hidden()
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border)
            .bg(tk.canvas)
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(text_size::caption()))
            .child(list)
            .vertical_scrollbar(&self.scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_ROWS, next_page};

    #[test]
    fn paging_skips_no_row_and_reaches_the_end() {
        let rows = 3 * MAX_ROWS;
        let mut first = 0;
        for _ in 0..4 {
            let next = next_page(first, rows);
            assert!(next <= first + MAX_ROWS);
            first = next;
        }
        assert!(first + MAX_ROWS >= rows);
        assert_eq!(next_page(0, 0), 0);
    }
}
