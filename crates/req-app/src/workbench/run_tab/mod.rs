//! The "Run" tab of a folder or collection: which saved requests to send and in what order, the
//! options, and the results as they arrive. The runner itself is `req_core::collection_runner`.

mod run_detail;
mod run_execution;
mod run_plan_list;
mod run_plan_rows;
mod run_results_list;
mod run_toolbar;

use crate::design_tokens::space;
use super::Workbench;
use super::request_tab::SendCancel;
use crate::ui::ui_context_menu::ContextMenu;
use gpui_kit::component::input::{EditorState, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::collection_runner::plan_run;
use req_core::item_path::ItemPath;
use req_core::run_report::{RunReport, RunResult, RunSummary};
use req_core::workspace_store::Workspace;
use run_plan_rows::{PlanRow, merge_plan};

pub(crate) enum RunTabEvent {
    OpenRequest(ItemPath),
    /// Show the sends of this run in Monitor.
    ShowInMonitor(String),
}

/// A run on its way; dropping it cancels the run.
pub(super) struct Running {
    pub cancel: SendCancel,
    pub total: usize,
    pub current: Option<String>,
}

pub(crate) struct RunView {
    /// The plan above the results: the panel is narrow.
    pub stacked: bool,
    workbench: WeakEntity<Workbench>,
    workspace: Workspace,
    folder: ItemPath,
    plan: Vec<PlanRow>,
    plan_error: Option<SharedString>,
    iterations: Entity<InputState>,
    delay: Entity<InputState>,
    stop_on_failure: bool,
    use_environment_cookies: bool,
    running: Option<Running>,
    /// Events of an older run are dropped.
    generation: u64,
    run_id: Option<String>,
    results: Vec<RunResult>,
    summary: RunSummary,
    report: Option<RunReport>,
    /// Why nothing was sent.
    error: Option<SharedString>,
    selected: Option<usize>,
    detail: Option<run_detail::Detail>,
    body: Entity<EditorState>,
    scroll: UniformListScrollHandle,
    menu: Option<(Entity<ContextMenu>, Subscription)>,
}

impl EventEmitter<RunTabEvent> for RunView {}

impl RunView {
    pub fn new(workbench: WeakEntity<Workbench>, workspace: Workspace, folder: ItemPath, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut number = |value: &'static str| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx);
                state.set_value(value, window, cx);
                state
            })
        };
        let (iterations, delay) = (number("1"), number("0"));
        let body = cx.new(|cx| EditorState::new(window, cx).language("json").line_number(true).soft_wrap(true).searchable(true));
        let mut this = Self {
            stacked: false,
            workbench,
            workspace,
            folder,
            plan: Vec::new(),
            plan_error: None,
            iterations,
            delay,
            stop_on_failure: false,
            use_environment_cookies: false,
            running: None,
            generation: 0,
            run_id: None,
            results: Vec::new(),
            summary: RunSummary::default(),
            report: None,
            error: None,
            selected: None,
            detail: None,
            body,
            scroll: UniformListScrollHandle::new(),
            menu: None,
        };
        this.reload_plan(cx);
        this
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn set_folder(&mut self, folder: ItemPath, cx: &mut Context<Self>) {
        self.folder = folder;
        self.reload_plan(cx);
    }

    /// Reads the saved requests again, off the UI thread.
    pub fn reload_plan(&mut self, cx: &mut Context<Self>) {
        let (workspace, folder) = (self.workspace.clone(), self.folder.clone());
        let read = folder.clone();
        let task = cx.background_spawn(async move { plan_run(&workspace, &read) });
        cx.spawn(async move |this, cx| {
            let plan = task.await;
            this.update(cx, |this, cx| {
                if this.folder != folder {
                    return;
                }
                match plan {
                    Ok(plan) => {
                        this.plan = merge_plan(&this.plan, &plan);
                        this.plan_error = None;
                    }
                    Err(err) => this.plan_error = Some(format!("{err:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = crate::design_tokens::tokens(cx);
        let results = v_flex()
            .flex_1()
            .min_w_0()
            .when(self.stacked, |d| d.w_full().min_h_0())
            .when(!self.stacked, |d| d.h_full())
            .gap(space::MD)
            .child(self.render_summary(cx))
            .child(self.render_results(cx))
            .children(self.render_detail(cx));
        v_flex()
            .size_full()
            .p(space::LG)
            .gap(space::LG)
            .text_color(tk.text)
            .child(self.render_toolbar(cx))
            .child(self.render_options(cx))
            .child(h_flex().flex_1().min_h_0().items_start().when(self.stacked, |d| d.flex_col()).gap(space::LG).child(self.render_plan(cx)).child(results))
            .children(self.menu.as_ref().map(|(menu, _)| menu.clone()))
    }
}
