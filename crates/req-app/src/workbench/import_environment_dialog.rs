//! Import window for a Postman environment file: choose the collection it becomes an environment
//! of. All its values are stored as secrets.

use super::Workbench;
use super::modals::Modal;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use crate::ui::ui_modal::modal_title;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::dashboard_panel_store::collections;
use req_core::postman_environment_import::{import_postman_environment, postman_environment_name};
use serde_json::Value;

pub(crate) struct EnvironmentImportForm {
    /// The file as read; it holds values, so nothing of it but the name is shown.
    json: Value,
    collections: Vec<String>,
    chosen: Option<String>,
}

impl Workbench {
    pub(super) fn open_environment_import(&mut self, json: Value, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        let collections = collections(ws).unwrap_or_default();
        let chosen = self.active_collection().filter(|c| collections.contains(c)).or_else(|| collections.first().cloned());
        self.modal = Some(Modal::ImportEnvironment(EnvironmentImportForm { json, collections, chosen }));
        cx.notify();
    }

    fn import_environment(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(Modal::ImportEnvironment(form))) = (self.workspace.clone(), &self.modal) else { return };
        let Some(collection) = form.chosen.clone() else { return };
        match import_postman_environment(&form.json, &ws, &collection) {
            Ok(done) => {
                self.modal = None;
                self.select_environment(&collection, Some(done.environment.clone()), cx);
                self.reload_lists(cx);
                ui_toast::show(Toast::success(format!("Imported environment {} into {collection} ({} variable(s), all secret)", done.environment, done.variables)), cx);
                if !done.hidden.is_empty() {
                    ui_toast::show(Toast::info(format!("The collection's own value wins for: {}", done.hidden.join(", "))), cx);
                }
            }
            Err(err) => ui_toast::show(Toast::error(format!("Couldn't import: {err:#}")), cx),
        }
        cx.notify();
    }

    pub(super) fn render_environment_import(&self, form: &EnvironmentImportForm, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let choices: Vec<_> = form
            .collections
            .iter()
            .map(|name| {
                let chosen = name.clone();
                segment(SharedString::from(format!("import-into-{name}")), name.clone(), form.chosen.as_ref() == Some(name), cx).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Modal::ImportEnvironment(form)) = &mut this.modal {
                        form.chosen = Some(chosen.clone());
                    }
                    cx.notify();
                }))
            })
            .collect();
        let ready = form.chosen.is_some();
        panel
            .child(modal_title(format!("Import environment {}", postman_environment_name(&form.json))))
            .child(if ready { "Into which collection?" } else { "Create a collection first: environments belong to one." })
            .child(div().id("import-collections").max_h(px(240.)).overflow_y_scroll().child(wrapping_segments(choices, cx)))
            .child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child("All values are stored as secrets, outside the workspace folder. You can make one visible later in the collection settings."))
            .child(
                h_flex()
                    .gap(space::MD)
                    .justify_end()
                    .child(ui_button("import-env-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    })))
                    .child(
                        ui_button("import-env-ok", ButtonVariant::Primary, ButtonSize::Md, false, !ready, cx)
                            .child(button_icon("import", icon::MD))
                            .child("Import")
                            .when(ready, |d| d.on_click(cx.listener(|this, _, _, cx| this.import_environment(cx)))),
                    ),
            )
    }
}
