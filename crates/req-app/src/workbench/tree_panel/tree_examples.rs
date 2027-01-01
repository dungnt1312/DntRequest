//! Saved response examples, listed under the request shown in the active tab.

use super::tree_filter::Row;
use super::{TreeEvent, TreePanel};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::button_icon;
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::response_examples_store::list_examples;

impl TreePanel {
    /// Reads the labels of the active request off the UI thread.
    pub(super) fn reload_examples(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(path)) = (self.workspace.clone(), self.active.clone()) else {
            self.examples.clear();
            return;
        };
        let wanted = path.clone();
        let task = cx.background_spawn(async move { list_examples(&ws, &path).unwrap_or_default() });
        cx.spawn(async move |this, cx| {
            let labels = task.await;
            this.update(cx, |this, cx| {
                if this.active.as_ref() == Some(&wanted) {
                    this.examples = labels;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Scrolls to a row; the examples listed under the active request are rows of the list too.
    pub(super) fn scroll_to_row(&self, rows: &[Row], index: usize) {
        let below_examples = rows[..index].iter().any(|row| !row.is_folder && self.active.as_ref() == Some(&row.path));
        self.scroll.scroll_to_item(if below_examples { index + self.examples.len() } else { index });
    }

    pub(super) fn render_examples(&self, depth: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tk = tokens(cx);
        let Some(path) = self.active.clone() else { return Vec::new() };
        self.examples
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let (path, label) = (path.clone(), label.clone());
                h_flex()
                    .id(("tree-example", index))
                    .flex_none()
                    .min_h(px(24.))
                    .items_center()
                    .gap(space::SM)
                    .pl(px(8. + (depth + 1) as f32 * 14.))
                    .rounded(px(radius::MD))
                    .cursor_pointer()
                    .hover(|s| s.bg(tk.hover))
                    .text_color(tk.text_secondary)
                    .text_size(px(text_size::caption()))
                    .child(div().flex_none().child(button_icon("file-text", icon::SM)))
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(TreeEvent::OpenExample { path: path.clone(), label: label.clone() })))
                    .into_any_element()
            })
            .collect()
    }
}
