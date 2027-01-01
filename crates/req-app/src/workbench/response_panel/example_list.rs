//! The saved examples of a request instead of its response: open, rename, note, delete.

use super::super::response_state::{Aside, ResponsePanel};
use super::note;
use super::status_bar::status_tone;
use crate::design_tokens::{radius, space, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::response_examples_store::{ExampleEntry, delete_example, list_example_entries};

/// `None` while loading.
pub(crate) type ExampleList = Option<Result<Vec<ExampleEntry>, String>>;

impl ResponsePanel {
    pub(crate) fn open_examples(&mut self, cx: &mut Context<Self>) {
        self.aside = Some(Aside::Examples(None));
        self.example_form = None;
        cx.notify();
        self.reload_example_list(cx);
    }

    /// Nothing to do while the list is not on screen.
    pub(super) fn reload_example_list(&mut self, cx: &mut Context<Self>) {
        let (Some(Aside::Examples(_)), Some(path), Some(workbench)) = (&self.aside, self.request_path(cx), self.workbench.upgrade()) else { return };
        let Some(workspace) = workbench.read(cx).workspace() else { return };
        let task = cx.background_spawn(async move { list_example_entries(&workspace, &path).map_err(|error| format!("{error:#}")) });
        cx.spawn(async move |this, cx| {
            let entries = task.await;
            this.update(cx, |this, cx| {
                if let Some(Aside::Examples(list)) = &mut this.aside {
                    *list = Some(entries);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn remove_example(&mut self, label: &str, cx: &mut Context<Self>) {
        let (Some(path), Some(workbench)) = (self.request_path(cx), self.workbench.upgrade()) else { return };
        let Some(workspace) = workbench.read(cx).workspace() else { return };
        match delete_example(&workspace, &path, label) {
            Ok(()) => {
                // The preview rows were the example's.
                self.preview = None;
                self.open_examples(cx);
                ui_toast::show(Toast::success("Example deleted"), cx);
            }
            Err(error) => ui_toast::show(Toast::error(format!("{error:#}")), cx),
        }
    }

    fn example_row(&self, index: usize, entry: &ExampleEntry, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let (open, edit, delete) = (entry.label.clone(), entry.clone(), entry.label.clone());
        let tone = if entry.status == 0 { Tone::Danger } else { status_tone(entry.status) };
        let status = if entry.status == 0 { entry.status_text.clone() } else { format!("{} {}", entry.status, entry.status_text).trim().to_string() };
        h_flex()
            .id(("example-row", index))
            .flex_none()
            .items_center()
            .gap(space::MD)
            .px(space::SM)
            .py(space::XS)
            .rounded(px(radius::MD))
            .cursor_pointer()
            .hover(|row| row.bg(tk.hover))
            .child(div().flex_none().child(ui_badge(status, tone, cx)))
            .child(div().flex_none().max_w(px(260.)).truncate().child(entry.label.clone()))
            .child(note(entry.note.clone(), cx).flex_1().min_w_0().truncate())
            .child(toolbar_button(("example-edit", index), "edit", "Edit name and note", ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.ask_example_changes(&edit, window, cx);
            })))
            .child(toolbar_button(("example-remove", index), "trash", "Delete example", ButtonSize::Sm, cx).text_color(tk.danger).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.remove_example(&delete, cx);
            })))
            .on_click(cx.listener(move |this, _, _, cx| this.show_example(&open, cx)))
    }

    pub(super) fn render_examples(&self, list: &ExampleList, cx: &mut Context<Self>) -> Div {
        let title = h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .child(self.back_button(cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Saved examples"))
            .child(note("stored with the request, secrets masked", cx));
        let root = v_flex().size_full().gap(space::SM).child(title).children(self.render_example_form(cx));
        match list {
            None => root.child(note("Loading…", cx)),
            Some(Err(error)) => root.child(div().text_color(tokens(cx).danger).child(error.clone())),
            Some(Ok(entries)) if entries.is_empty() => root.child(note("This request has no examples yet. Send it, then use \"Save as example\" above the response.", cx)),
            Some(Ok(entries)) => {
                let rows: Vec<_> = entries.iter().enumerate().map(|(index, entry)| self.example_row(index, entry, cx)).collect();
                root.child(v_flex().id("example-rows").flex_1().min_h_0().overflow_y_scroll().children(rows))
            }
        }
    }
}
