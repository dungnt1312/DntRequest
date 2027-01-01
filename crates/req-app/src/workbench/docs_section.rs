//! Markdown notes with a rendered preview: the Docs section of a request, and the description of a folder or collection.

use super::Workbench;
use super::request_tab::RequestTab;
use crate::design_tokens::{radius, space, tokens};
use crate::ui::ui_toolbar::{segment, segments};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

impl Workbench {
    pub(super) fn render_docs_section(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let id = tab.id;
        docs_editor(id as usize, &tab.docs, tab.docs_preview, cx, move |this: &mut Self, preview, _| {
            if let Some(tab) = this.tab_mut(id) {
                tab.docs_preview = preview;
            }
        })
    }
}

/// Of the text `docs`.
pub(super) fn docs_state(docs: &str, window: &mut Window, cx: &mut Context<EditorState>) -> EditorState {
    let mut state = EditorState::new(window, cx).language("markdown").line_number(false).folding(false).soft_wrap(true);
    state.set_value(docs.to_string(), window, cx);
    state
}

/// Fills the space it gets. `set_preview` turns between the text and how it looks.
pub(super) fn docs_editor<T: 'static>(id: usize, docs: &Entity<EditorState>, preview: bool, cx: &mut Context<T>, set_preview: impl Fn(&mut T, bool, &mut Context<T>) + Copy + 'static) -> Div {
    let mode = |label: &'static str, wanted: bool, cx: &mut Context<T>| {
        segment(label, label, preview == wanted, cx).on_click(cx.listener(move |this, _, _, cx| {
            set_preview(this, wanted, cx);
            cx.notify();
        }))
    };
    let frame = div().flex_1().min_h(px(60.)).rounded(px(radius::MD)).border_1().border_color(tokens(cx).border).overflow_hidden();
    let content = if preview {
        let text = docs.read(cx).value();
        let shown: SharedString = if text.trim().is_empty() { "_Nothing written yet._".into() } else { text };
        frame.child(div().id("docs-preview").size_full().p(space::LG).overflow_y_scroll().child(TextView::markdown(("docs-markdown", id), shown)))
    } else {
        frame.child(Editor::new(docs).h_full().appearance(false))
    };
    v_flex().size_full().gap(space::MD).child(h_flex().flex_none().child(segments(cx).child(mode("Write", false, cx)).child(mode("Preview", true, cx)))).child(content)
}
