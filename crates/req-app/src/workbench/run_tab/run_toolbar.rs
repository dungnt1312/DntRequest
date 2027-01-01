//! Top of the Run tab: what is run with which environment, Run / Stop and what follows a finished
//! run, and the options.

use crate::ui::ui_text_field::ui_text_field;
use super::RunView;
use crate::app_commands::{CommandId, shortcut};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_context_menu::{ContextMenu, MenuItem};
use crate::ui::ui_layout::page_header;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::run_report_export::{ReportFormat, export_report};
use req_core::schedule_runner::JobId;

impl RunView {
    /// The one selected in the panel for this collection. Not while the workbench is updated.
    fn environment(&self, cx: &App) -> Option<String> {
        self.workbench.upgrade()?.read(cx).selected_environment(self.folder.collection())
    }

    fn open_export_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let items = [("JUnit XML…", ReportFormat::Junit), ("JSON…", ReportFormat::Json)]
            .map(|(label, format)| {
                let this = this.clone();
                MenuItem::new(label, move |_, cx| {
                    this.update(cx, |this, cx| this.export(format, cx)).ok();
                })
            })
            .into();
        let menu = cx.new(|cx| ContextMenu::new(position, items, window, cx));
        let sub = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.menu = None;
            cx.notify();
        });
        self.menu = Some((menu, sub));
        cx.notify();
    }

    fn export(&mut self, format: ReportFormat, cx: &mut Context<Self>) {
        let Some(report) = self.report.clone() else { return };
        let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default();
        let name = format!("{} run.{}", self.folder.name(), format.extension());
        let picked = crate::offscreen_capture_mode::pick_new_path(&home, &name, cx);
        cx.spawn(async move |_, cx| {
            let Some(path) = picked.await else { return };
            let shown = path.display().to_string();
            let written = cx.background_spawn(async move { export_report(&report, format).and_then(|text| Ok(std::fs::write(&path, text)?)) }).await;
            cx.update(|cx| match written {
                Ok(()) => ui_toast::show(Toast::success(format!("Exported {shown}")), cx),
                Err(err) => ui_toast::show(Toast::error(format!("Couldn't export: {err:#}")), cx),
            });
        })
        .detach();
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let environment = self.environment(cx);
        let subtitle = match &environment {
            Some(name) => format!("{} · environment {name}", self.folder),
            None => format!("{} · no environment", self.folder),
        };
        let header = page_header(format!("Run {}", self.folder.name()), Some(subtitle.into()), cx);
        if self.running.is_some() {
            let stopping = self.is_stopping();
            let stop = ui_button("run-stop", ButtonVariant::Danger, ButtonSize::Md, false, stopping, cx)
                .child(button_icon("stop", icon::MD))
                .child(if stopping { "Stopping…" } else { "Stop" })
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)));
            return header.child(stop);
        }
        let failed = self.report.as_ref().map(|report| report.failed_paths()).unwrap_or_default();
        let finished = self.report.is_some();
        let failed_only = (!failed.is_empty()).then(|| {
            let environment = environment.clone();
            ui_button("run-failed", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
                .child(button_icon("refresh", icon::MD))
                .child(format!("Run failed only ({})", failed.len()))
                .on_click(cx.listener(move |this, _, _, cx| this.start(environment.clone(), Some(failed.iter().cloned().collect()), cx)))
        });
        let export = finished.then(|| {
            ui_button("run-export", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
                .child(button_icon("download", icon::MD))
                .child("Export")
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.open_export_menu(event.position(), window, cx)))
        });
        let ws = self.workspace.clone();
        let job = JobId::CommandLine { path: self.folder.as_str().to_string(), environment: environment.clone() };
        let approve = ui_button("run-approve-command-line", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
            .child(button_icon("check", icon::MD))
            .child("Approve for command line")
            .tooltip(|window, cx| Tooltip::new("Lets \"ReqStudio.exe run\" send this folder with this environment, until something in it changes").build(window, cx))
            .on_click(move |_, _, cx| crate::schedule_service::approve(ws.clone(), job.clone(), cx));
        let none = !self.plan.iter().any(|row| row.on);
        let run = ui_button("run-start", ButtonVariant::Primary, ButtonSize::Md, false, none, cx)
            .child(button_icon("play", icon::MD))
            .child(if finished { "Run again" } else { "Run" })
            .children(shortcut(CommandId::SendRequest).map(|keys| div().text_size(px(text_size::micro())).child(keys)))
            .when(!none, |b| b.on_click(cx.listener(move |this, _, _, cx| this.start(environment.clone(), None, cx))));
        header.child(approve).children(export).children(failed_only).child(run)
    }

    pub(super) fn render_options(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let label = |text: &'static str| div().flex_none().text_color(tk.text_secondary).child(text);
        let number = |input: &Entity<InputState>, width: f32| div().flex_none().w(px(width)).child(ui_text_field(Input::new(input), ButtonSize::Md, cx));
        let group = || h_flex().flex_none().items_center().gap(space::MD);
        // The text wraps where the panel is narrow.
        let switch = |switch: Switch, text: &'static str| h_flex().max_w_full().items_center().gap(space::MD).child(div().flex_none().child(switch)).child(div().min_w_0().text_color(tk.text_secondary).child(text));
        let stop = Switch::new("run-stop-on-failure").checked(self.stop_on_failure).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.stop_on_failure = *on;
            cx.notify();
        }));
        let cookies = Switch::new("run-real-cookies").checked(self.use_environment_cookies).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.use_environment_cookies = *on;
            cx.notify();
        }));
        h_flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x(space::XXL)
            .gap_y(space::MD)
            .child(group().child(label("Iterations")).child(number(&self.iterations, 64.)))
            .child(group().child(label("Delay (ms)")).child(number(&self.delay, 76.)))
            .child(switch(stop, "Stop on first failure"))
            .child(switch(cookies, "Use and change the stored cookies (off = a copy for this run)"))
    }
}
