//! The workbench's small windows over the editor column: the name prompt (new request / folder), discard confirmation and import (cURL text or a file).

use crate::ui::ui_text_field::{ui_text_area, ui_text_field};
use super::Workbench;
use crate::app_commands::{CommandId, shortcut};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::{ModalSize, modal_layer, modal_panel, modal_title};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::item_path::ItemPath;

#[derive(Clone)]
pub(crate) enum NamePurpose {
    NewRequest { parent: Option<ItemPath> },
    NewWebSocket { parent: Option<ItemPath> },
    NewFolder { parent: Option<ItemPath> },
}

impl NamePurpose {
    fn title(&self) -> String {
        match self {
            NamePurpose::NewRequest { parent: Some(parent) } => format!("New request in {parent}"),
            NamePurpose::NewRequest { parent: None } => "New request".into(),
            NamePurpose::NewWebSocket { parent: Some(parent) } => format!("New WebSocket in {parent}"),
            NamePurpose::NewWebSocket { parent: None } => "New WebSocket".into(),
            NamePurpose::NewFolder { parent: Some(parent) } => format!("New folder in {parent}"),
            NamePurpose::NewFolder { parent: None } => "New collection".into(),
        }
    }

    fn hint(&self) -> &'static str {
        match self {
            NamePurpose::NewWebSocket { .. } => "Name of the connection; you can type subfolder/name.",
            NamePurpose::NewRequest { .. } => "Request name; you can type subfolder/name.",
            _ => "Don't use the characters < > : \" | ? * \\",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Discard {
    Tab(u64),
    Quit,
}

pub(crate) enum Modal {
    Name { purpose: NamePurpose, input: Entity<InputState>, error: Option<SharedString>, _sub: Subscription },
    /// Where a request is saved for the first time, or as a copy.
    SaveTo(super::save_request_dialog::OpenSaveDialog),
    /// Unsaved edits would be lost by closing a tab or quitting.
    ConfirmDiscard(Discard),
    Import { input: Entity<TextareaState>, error: Option<SharedString> },
    ImportEnvironment(super::import_environment_dialog::EnvironmentImportForm),
    OpenApi(super::import_openapi_dialog::OpenApiForm),
    ImportReport(super::import_file_dialogs::ImportReport),
    Code(super::copy_as_code_dialog::CodeForm),
    Check(super::check_dialog::CheckForm),
}

impl Workbench {
    pub(crate) fn open_name_prompt(&mut self, purpose: NamePurpose, initial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let initial = initial.to_string();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Name");
            state.set_value(initial, window, cx);
            state
        });
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_name(window, cx);
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.modal = Some(Modal::Name { purpose, input, error: None, _sub: sub });
        cx.notify();
    }

    fn submit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Name { purpose, input, .. }) = &self.modal else { return };
        let (purpose, typed) = (purpose.clone(), input.read(cx).value().trim().to_string());
        if let Err(err) = self.apply_name(purpose, &typed, window, cx) {
            if let Some(Modal::Name { error, .. }) = &mut self.modal {
                *error = Some(format!("{err:#}").into());
            }
            cx.notify();
        }
    }

    pub(crate) fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextareaState::new(window, cx).rows(8).placeholder("Paste a cURL command here, for example:\ncurl -X POST https://api.example.com/login \\\n  -H 'Content-Type: application/json' \\\n  -d '{\"user\":\"a\"}'"));
        input.update(cx, |state, cx| state.focus(window, cx));
        self.modal = Some(Modal::Import { input, error: None });
        cx.notify();
    }

    fn close_modal_listener(cx: &mut Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
            this.modal = None;
            cx.notify();
        })
    }

    /// The open modal with its scrim, or nothing.
    pub(crate) fn render_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tk = tokens(cx);
        let modal = self.modal.as_ref()?;
        let close_listener = Self::close_modal_listener;
        let small = |id: &'static str, cx: &App| modal_panel(id, ModalSize::Medium, cx).max_w(px(520.)).p(space::XXL).gap(space::LG);
        let panel = match modal {
            Modal::ImportEnvironment(form) => self.render_environment_import(form, small("import-env-panel", cx), cx),
            Modal::OpenApi(form) => self.render_openapi_import(form, cx),
            Modal::ImportReport(report) => self.render_import_report(report, small("import-report-panel", cx), cx),
            Modal::Code(form) => self.render_code_form(form, cx),
            Modal::SaveTo(open) => small("save-to-panel", cx).child(open.dialog.clone()),
            Modal::Check(form) => self.render_check_form(form, small("check-panel", cx), cx),
            Modal::Name { purpose, input, error, .. } => small("name-panel", cx)
                .child(modal_title(purpose.title()))
                .child(div().child(ui_text_field(Input::new(input), ButtonSize::Md, cx)))
                .child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(purpose.hint()))
                .children(error.clone().map(|e| div().text_size(px(text_size::caption())).text_color(tk.danger).child(e)))
                .child(
                    h_flex()
                        .gap(space::MD)
                        .justify_end()
                        .child(ui_button("name-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(close_listener(cx)))
                        .child(ui_button("name-ok", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child("OK").on_click(cx.listener(|this, _, window, cx| this.submit_name(window, cx)))),
                ),
            Modal::ConfirmDiscard(target) => {
                let target = *target;
                let again = |keys: Option<String>| keys.map(|k| format!(" Press {k} again to confirm, or Esc to go back.")).unwrap_or_default();
                let (title, text, action) = match target {
                    Discard::Tab(_) => ("Close unsaved tab?", format!("This tab has unsaved changes. Closing the tab discards them.{}", again(shortcut(CommandId::CloseTab))), "Close without saving"),
                    Discard::Quit => ("Quit with unsaved changes?", "Some tabs are unsaved (yellow dot). Quitting discards those changes; close the window again to quit, or press Esc to go back.".to_string(), "Quit without saving"),
                };
                small("discard-panel", cx).child(modal_title(title)).child(div().child(text)).child(
                    h_flex()
                        .gap(space::MD)
                        .justify_end()
                        .child(ui_button("discard-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Go back").on_click(close_listener(cx)))
                        .child(ui_button("discard-ok", ButtonVariant::Danger, ButtonSize::Md, false, false, cx).child(action).on_click(cx.listener(move |this, _, _, cx| {
                            this.modal = None;
                            match target {
                                Discard::Tab(id) => this.close_tab(id, cx),
                                Discard::Quit => cx.emit(super::WorkbenchEvent::QuitConfirmed),
                            }
                        }))),
                )
            }
            Modal::Import { input, error } => small("import-panel", cx)
                .max_w(px(640.))
                .child(modal_title("Import"))
                .child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child("A file: OpenAPI 3 / Swagger 2, Postman, Insomnia v4, HAR or .http. A Bruno collection is a folder. Or paste a cURL command below."))
                .child(ui_text_area(Textarea::new(input), cx))
                .children(error.clone().map(|e| div().text_size(px(text_size::caption())).text_color(tk.danger).child(e)))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(space::MD)
                        .child(ui_button("import-file", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("file-text", icon::MD)).child("Choose file…").on_click(cx.listener(|this, _, window, cx| this.pick_import_file(false, window, cx))))
                        .child(ui_button("import-folder", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("file-text", icon::MD)).child("Choose Bruno folder…").on_click(cx.listener(|this, _, window, cx| this.pick_import_file(true, window, cx))))
                        .child(div().flex_1())
                        .child(ui_button("import-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(close_listener(cx)))
                        .child(ui_button("import-curl", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("import", icon::MD)).child("Create request from cURL").on_click(cx.listener(|this, _, window, cx| {
                            let Some(Modal::Import { input, .. }) = &this.modal else { return };
                            let text = input.read(cx).value().to_string();
                            if let Err(err) = this.import_curl_text(&text, window, cx) {
                                if let Some(Modal::Import { error, .. }) = &mut this.modal {
                                    *error = Some(format!("{err:#}").into());
                                }
                                cx.notify();
                            }
                        }))),
                ),
        };
        Some(modal_layer("workbench-scrim", cx).on_click(close_listener(cx)).child(panel).into_any_element())
    }
}
