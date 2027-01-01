//! "Choose file…" of the import window: the file is recognised in the background; an OpenAPI file
//! opens its preview, a Postman environment asks for its collection, anything else becomes a new
//! collection, followed by a list of what could not be taken over.

use super::Workbench;
use super::modals::Modal;
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::ui::ui_modal::modal_title;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::import_file::{ImportFile, import_foreign, recognise};
use req_core::openapi_import::OpenApiFile;
use req_core::postman_collection_import::ImportSummary;
use std::path::PathBuf;

/// What an import left for the user to look at.
pub(crate) struct ImportReport {
    pub title: String,
    pub lines: Vec<String>,
}

enum Outcome {
    OpenApi(OpenApiFile),
    Environment(serde_json::Value),
    Done { format: &'static str, summary: ImportSummary },
}

impl Workbench {
    /// `folder`: a Bruno collection is a folder, not a file.
    pub(super) fn pick_import_file(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: Some(if folder { "Choose a Bruno collection folder" } else { "Choose a file to import" }.into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(file) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| this.open_import_file(file, window, cx)).ok();
        })
        .detach();
    }

    pub(super) fn open_import_file(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    anyhow::Ok(match recognise(&file)? {
                        ImportFile::OpenApi(spec) => Outcome::OpenApi(spec),
                        ImportFile::PostmanEnvironment(json) => Outcome::Environment(json),
                        ImportFile::Collection(foreign) => Outcome::Done { format: foreign.format(), summary: import_foreign(&ws, foreign)? },
                    })
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.modal = None;
                match result {
                    Ok(Outcome::OpenApi(spec)) => this.open_openapi_import(spec, window, cx),
                    Ok(Outcome::Environment(json)) => this.open_environment_import(json, cx),
                    Ok(Outcome::Done { format, summary }) => {
                        this.reload_lists(cx);
                        let done = format!("Imported {format} collection {} ({} request(s))", summary.collection, summary.requests);
                        this.show_import_report(done, summary.skipped, cx);
                    }
                    Err(err) => ui_toast::show(Toast::error(format!("Couldn't import: {err:#}")), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A toast when all went over, else the list of what needs a look.
    pub(super) fn show_import_report(&mut self, title: String, lines: Vec<String>, cx: &mut Context<Self>) {
        if lines.is_empty() {
            ui_toast::show(Toast::success(title), cx);
        } else {
            self.modal = Some(Modal::ImportReport(ImportReport { title, lines }));
        }
        cx.notify();
    }

    pub(super) fn render_import_report(&self, report: &ImportReport, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let lines = report.lines.iter().map(|line| h_flex().items_start().gap(space::MD).child(div().flex_none().text_color(tk.text_tertiary).child("•")).child(div().flex_1().min_w_0().child(line.clone())));
        panel
            .max_w(px(680.))
            .child(modal_title(report.title.clone()))
            .child(div().text_color(tk.text_secondary).child("Not taken over, or in need of a look:"))
            .child(v_flex().id("import-report-lines").max_h(px(320.)).overflow_y_scroll().gap(space::XS).text_size(px(text_size::caption())).children(lines))
            .child(h_flex().justify_end().child(ui_button("import-report-ok", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child("OK").on_click(cx.listener(|this, _, _, cx| {
                this.modal = None;
                cx.notify();
            }))))
    }
}
