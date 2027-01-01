//! The row with name and note of a response example: for "Save as example", and to change one that is saved.

use super::super::response_state::ResponsePanel;
use super::note;
use crate::design_tokens::{icon, space};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_text_field::ui_text_field;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;
use req_core::response_examples_store::{ExampleEntry, edit_example, save_noted_example};

pub(crate) struct ExampleForm {
    name: Entity<InputState>,
    note: Entity<InputState>,
    /// The example it changes; `None` = a new one of the response on screen.
    changes: Option<String>,
    _subs: [Subscription; 2],
}

impl ResponsePanel {
    pub(crate) fn ask_example_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(status) = self.shown.as_ref().map(|s| format!("{} {}", s.data.status, s.data.status_text)) else {
            return ui_toast::show(Toast::info("Send the request first"), cx);
        };
        if self.request_path(cx).is_none() {
            return ui_toast::show(Toast::info("Save the request first, then save examples of it"), cx);
        }
        self.aside = None;
        self.open_example_form(status.trim(), "", None, window, cx);
    }

    pub(super) fn ask_example_changes(&mut self, entry: &ExampleEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.open_example_form(&entry.label, &entry.note, Some(entry.label.clone()), window, cx);
    }

    fn open_example_form(&mut self, name: &str, note: &str, changes: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let mut field = |hint: &'static str, text: &str| {
            let text = text.to_string();
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(hint);
                state.set_value(text, window, cx);
                state
            })
        };
        let (name, note) = (field("Example name", name), field("Note (optional)", note));
        let subs = [&name, &note].map(|input| {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_example_form(cx);
                }
            })
        });
        name.update(cx, |input, cx| input.focus(window, cx));
        self.example_form = Some(ExampleForm { name, note, changes, _subs: subs });
        cx.notify();
    }

    fn submit_example_form(&mut self, cx: &mut Context<Self>) {
        let (Some(form), Some(path), Some(workbench)) = (&self.example_form, self.request_path(cx), self.workbench.upgrade()) else { return };
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let (name, note, changes) = (text(&form.name), text(&form.note), form.changes.clone());
        let workbench = workbench.read(cx);
        let Some(workspace) = workbench.workspace() else { return };
        let task = match changes {
            Some(label) => cx.background_spawn(async move { edit_example(&workspace, &path, &label, &name, &note) }),
            None => {
                let doc = workbench.tabs.iter().find(|tab| tab.path.as_ref() == Some(&path)).map(|tab| tab.to_doc(cx));
                let (Some(doc), Some(data)) = (doc, self.shown.as_ref().map(|shown| shown.data.clone())) else { return };
                cx.background_spawn(async move { save_noted_example(&workspace, &path, &name, &note, &doc, &data) })
            }
        };
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(example) => {
                    this.example_form = None;
                    this.reload_example_list(cx);
                    ui_toast::show(Toast::success(format!("Example \"{}\" saved, secrets as {{{{name}}}}", example.label)), cx);
                    cx.notify();
                }
                // The form stays, with what was typed.
                Err(error) => ui_toast::show(Toast::error(format!("{error:#}")), cx),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_example_form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let form = self.example_form.as_ref()?;
        let field = |input: &Entity<InputState>, width: f32| div().flex_1().min_w(px(120.)).max_w(px(width)).child(ui_text_field(Input::new(input), ButtonSize::Sm, cx));
        let fields = [field(&form.name, 260.), field(&form.note, 420.)];
        Some(
            h_flex()
                .flex_none()
                .flex_wrap()
                .gap(space::MD)
                .items_center()
                .child(note(if form.changes.is_some() { "Edit example" } else { "Save as example" }, cx))
                .children(fields)
                .child(ui_button("example-cancel", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                    this.example_form = None;
                    cx.notify();
                })))
                .child(ui_button("example-save", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx).child(button_icon("check", icon::SM)).child("Save").on_click(cx.listener(|this, _, _, cx| this.submit_example_form(cx)))),
        )
    }
}
