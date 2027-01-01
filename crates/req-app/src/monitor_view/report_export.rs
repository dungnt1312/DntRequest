//! "Export": the rows matching the range and filters as CSV, or a summary of them as Markdown or
//! HTML, each with the bucketed numbers of the value panels, written where the user picks in the save dialog. Only the masked log is read.

use super::MonitorView;
use super::monitor_format::{month_day, clock};
use crate::ui::ui_context_menu::{ContextMenu, MenuItem};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::monitor_report_export::{csv, summary};
use req_core::monitor_report_summary::{html, markdown};
use req_core::response_value_series::value_reports;

#[derive(Clone, Copy)]
enum Format {
    Csv,
    Markdown,
    Html,
}

impl Format {
    fn file_name(self) -> &'static str {
        match self {
            Format::Csv => "requests.csv",
            Format::Markdown => "request-report.md",
            Format::Html => "request-report.html",
        }
    }
}

impl MonitorView {
    pub(super) fn open_export_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let item = |label: &'static str, format: Format| {
            let this = this.clone();
            MenuItem::new(label, move |_, cx| {
                this.update(cx, |this, cx| this.export(format, cx)).ok();
            })
        };
        let items = vec![item("Rows as CSV…", Format::Csv), item("Summary as Markdown…", Format::Markdown), item("Summary as HTML…", Format::Html)];
        let menu = cx.new(|cx| ContextMenu::new(position, items, window, cx));
        let sub = cx.subscribe(&menu, |this, menu, _: &DismissEvent, cx| {
            if this.export_menu.as_ref().is_some_and(|(open, _)| *open == menu) {
                this.export_menu = None;
                cx.notify();
            }
        });
        self.export_menu = Some((menu, sub));
        cx.notify();
    }

    fn export(&mut self, format: Format, cx: &mut Context<Self>) {
        let now = req_core::app_paths::now_ms();
        let (from, to) = self.range.window(now);
        let project = self.project();
        let filter = self.filters.log_filter(project.as_ref(), from, Some(to));
        let place = project.map_or_else(|| "all projects".to_string(), |project| format!("project {}", crate::open_projects::label_of(&project, cx)));
        let filtered = if self.filters.is_empty() { "all requests" } else { "filtered requests" };
        let period = format!("{} {} to {} {} (local time), {place}, {filtered}", month_day(from), clock(from), month_day(to), clock(to));
        let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default();
        let picked = crate::offscreen_capture_mode::pick_new_path(&home, format.file_name(), cx);
        let (log, workspace, step) = (self.log.clone(), self.workspace.clone(), self.range.bars().0);
        cx.spawn(async move |_, cx| {
            let Some(path) = picked.await else { return };
            let written = cx
                .background_spawn(async move {
                    let log = log.open()?;
                    let values = workspace.map_or_else(|| Ok(Vec::new()), |ws| value_reports(&ws, &log, &filter, step)).map_err(|err| format!("{err:#}"))?;
                    let text = match format {
                        Format::Csv => csv(&log, &filter, &values),
                        Format::Markdown => summary(&log, &filter, values).map(|s| markdown(&s, &period)),
                        Format::Html => summary(&log, &filter, values).map(|s| html(&s, &period)),
                    }
                    .map_err(|err| format!("{err:#}"))?;
                    std::fs::write(&path, text).map_err(|err| err.to_string())?;
                    Ok::<_, String>(path)
                })
                .await;
            cx.update(|cx| match written {
                Ok(path) => ui_toast::show(Toast::success(format!("Exported {}", path.display())), cx),
                Err(err) => ui_toast::show(Toast::error(format!("Couldn't export: {err}")), cx),
            });
        })
        .detach();
    }
}
