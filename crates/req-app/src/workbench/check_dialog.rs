//! "Schedule check": run a saved request every N minutes and expect a status, or a whole folder and
//! expect its tests to pass. The check uses the
//! environment selected for the collection when it is saved.

use crate::ui::ui_text_field::ui_text_field;
use super::Workbench;
use super::modals::Modal;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::modal_title;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::schedule_runner::JobId;
use req_core::scheduled_check_store::{ScheduledCheck, find_check, remove_check, save_check};

const REQUEST_NOTE: &str = "Runs only while the app is open, with the selected environment, after you approve what it sends.";
const FOLDER_NOTE: &str = "Sends every request of the folder that is not marked \"skip in runs\", and reports a failure when one of them or its assertions fails. Runs only while the app is open, with the selected environment, after you approve what it sends.";

pub(crate) struct CheckForm {
    path: ItemPath,
    /// All requests of a folder or collection.
    folder: bool,
    every: Entity<InputState>,
    status: Entity<InputState>,
    exists: bool,
    error: Option<SharedString>,
}

impl Workbench {
    pub(crate) fn open_check_dialog(&mut self, path: ItemPath, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        let existing = find_check(ws, &path);
        let mut input = |value: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx);
                state.set_value(value, window, cx);
                state
            })
        };
        let every = input(existing.as_ref().map_or(5, |c| c.every_minutes).to_string(), cx);
        let status = input(existing.as_ref().map_or(200, |c| c.expect_status).to_string(), cx);
        self.modal = Some(Modal::Check(CheckForm { path, folder, every, status, exists: existing.is_some(), error: None }));
        cx.notify();
    }

    fn submit_check(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(Modal::Check(form))) = (self.workspace.clone(), &self.modal) else { return };
        let number = |input: &Entity<InputState>| input.read(cx).value().trim().parse::<u32>().ok();
        let (every, status) = (number(&form.every), number(&form.status).and_then(|s| u16::try_from(s).ok()));
        let (path, folder) = (form.path.clone(), form.folder);
        let saved = match (every, status) {
            (Some(every_minutes), Some(expect_status)) => {
                let environment = self.selected_environment(path.collection());
                save_check(&ws, ScheduledCheck { request: path.as_str().to_string(), folder, environment, every_minutes, expect_status })
            }
            _ => Err(anyhow::anyhow!("enter whole numbers")),
        };
        match saved {
            Ok(()) => {
                self.modal = None;
                crate::schedule_service::saved(ws, JobId::Check(path.as_str().to_string()), cx);
                ui_toast::show(Toast::success(format!("Check of {path} saved")), cx);
            }
            Err(err) => {
                if let Some(Modal::Check(form)) = &mut self.modal {
                    form.error = Some(format!("{err:#}").into());
                }
            }
        }
        cx.notify();
    }

    fn drop_check(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(Modal::Check(form))) = (&self.workspace, &self.modal) else { return };
        if let Err(err) = remove_check(ws, &form.path) {
            ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        self.modal = None;
        cx.notify();
    }

    pub(super) fn render_check_form(&self, form: &CheckForm, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let field = |label: &'static str, input: &Entity<InputState>| {
            v_flex().flex_1().gap(space::XS).child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(label)).child(div().child(ui_text_field(Input::new(input), ButtonSize::Md, cx)))
        };
        let remove = form.exists.then(|| ui_button("check-delete", ButtonVariant::Danger, ButtonSize::Md, false, false, cx).child("Remove check").on_click(cx.listener(|this, _, _, cx| this.drop_check(cx))));
        panel
            .child(modal_title("Schedule check"))
            .child(div().truncate().text_color(tk.text_secondary).child(form.path.as_str().to_string()))
            .child(h_flex().gap(space::MD).child(field("Run every N minutes", &form.every)).children((!form.folder).then(|| field("Expected status", &form.status))))
            .child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(if form.folder { FOLDER_NOTE } else { REQUEST_NOTE }))
            .children(form.error.clone().map(|e| div().text_size(px(text_size::caption())).text_color(tk.danger).child(e)))
            .child(
                h_flex()
                    .gap(space::MD)
                    .children(remove)
                    .child(div().flex_1())
                    .child(ui_button("check-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    })))
                    .child(ui_button("check-save", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child("Save check").on_click(cx.listener(|this, _, _, cx| this.submit_check(cx)))),
            )
    }
}
