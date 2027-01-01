//! The Monitor view: what was sent, by whom and how it went. Title row with the range picker and
//! "Clear log", KPI tiles, the chart, the top failing requests and the log table with its detail
//! drawer. All log reads run in the background; the last result stays on screen and is refreshed
//! every 2 s while the view is shown.

mod agent_activity;
mod approval_row;
mod checks_card;
mod custom_range;
mod dashboard;
mod kpi_tiles;
mod latency_chart;
mod latency_table;
mod log_detail_body;
mod log_detail_drawer;
mod log_filters;
mod log_table;
mod monitor_data_refresh;
mod monitor_format;
pub(crate) use monitor_format::caller_text;
mod monitor_layout;
mod hook_requests;
mod monitor_project_picker;
mod monitor_query;
mod monitor_range;
mod monitor_tabs;
mod outcome_choice;
mod report_export;
mod requests_chart;
mod send_again;
mod top_failing;

pub(crate) use agent_activity::start_of_today;
pub(crate) use monitor_format::{row_time, size as size_text};
pub(crate) use monitor_project_picker::{NO_PROJECT, PROJECT_NOT_NAMED};
pub use monitor_range::Range;

use crate::request_log_service::LogHandle;
use crate::ui::ui_context_menu::ContextMenu;
use gpui_kit::component::input::{InputEvent, InputState};
use crate::workbench::SettingsPart;
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::project_ref::ProjectKey;
use req_core::request_log_query::LogRow;
use req_core::workspace_store::Workspace;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MonitorTab {
    Overview,
    Dashboards,
    AgentActivity,
}

/// Below this width the cards stack and the table drops columns.
pub const COMPACT_W: f32 = 640.;

pub enum MonitorEvent {
    RangeChanged(Range),
    /// In a panel that shows this project.
    Open(ProjectKey, MonitorPlace),
}

#[derive(Clone)]
pub enum MonitorPlace {
    Request(ItemPath),
    /// The settings tab of a collection, and what of it.
    Settings(String, SettingsPart),
    /// The Run tab of a folder.
    Run(ItemPath),
}

impl EventEmitter<MonitorEvent> for MonitorView {}

pub struct MonitorView {
    log: LogHandle,
    pub(crate) focus: FocusHandle,
    range: Range,
    custom_form: Option<custom_range::CustomRangeForm>,
    export_menu: Option<(Entity<ContextMenu>, Subscription)>,
    /// Width of the centre area, told by the root view; narrow layouts below `COMPACT_W`.
    pub(crate) width: f32,
    tab: MonitorTab,
    dashboards: Entity<dashboard::DashboardView>,
    activity: Entity<agent_activity::ActivityView>,
    chart: latency_chart::ChartKind,
    /// The table shows one row per request instead of the log.
    by_request: bool,
    filters: monitor_query::TableFilters,
    search: Entity<InputState>,
    menu: Option<log_filters::FilterMenu>,
    /// Last snapshot (its `rows` are moved into `rows`).
    data: monitor_query::Snapshot,
    rows: Vec<LogRow>,
    loaded: bool,
    error: Option<SharedString>,
    refresh: monitor_data_refresh::RefreshState,
    scroll: UniformListScrollHandle,
    drawer: Option<log_detail_drawer::Drawer>,
    confirm_clear: bool,
    /// "Also clear agent activity" in that question.
    clear_activity: bool,
    /// The project it is about; `None` = all of them (`monitor_project_picker`).
    workspace: Option<Workspace>,
    /// Top folders of the workspace, for the collection filter.
    collections: Vec<String>,
}

impl MonitorView {
    pub fn new(log: LogHandle, range: Range, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search URL or request path"));
        cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = search.read(cx).value().to_string();
                if this.filters.text != text {
                    this.filters.text = text;
                    this.filters_changed(cx);
                }
            }
        })
        .detach();
        let dashboards = cx.new(|cx| dashboard::DashboardView::new(log.clone(), range, cx));
        let activity = cx.new(|_| agent_activity::ActivityView::new(log.clone(), range));
        cx.subscribe_in(&activity, window, Self::on_activity_event).detach();
        let status = crate::schedule_service::status(cx);
        cx.observe(&status, |this, _, cx| {
            // Check results on screen follow the runs.
            if this.refresh_running() {
                this.reload(cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            log,
            tab: MonitorTab::Overview,
            custom_form: None,
            export_menu: None,
            width: 1000.,
            dashboards,
            activity,
            chart: Default::default(),
            by_request: false,
            focus: cx.focus_handle(),
            range,
            filters: Default::default(),
            search,
            menu: None,
            data: Default::default(),
            rows: Vec::new(),
            loaded: false,
            error: None,
            refresh: Default::default(),
            scroll: UniformListScrollHandle::new(),
            drawer: None,
            confirm_clear: false,
            clear_activity: false,
            workspace: None,
            collections: Vec::new(),
        }
    }

    pub(crate) fn filter_by_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.search.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        self.filters.text = text;
        self.filters_changed(cx);
    }

    /// Only the sends of one collection run, over a range that is sure to hold it.
    pub(crate) fn show_run(&mut self, run: String, cx: &mut Context<Self>) {
        self.set_tab(MonitorTab::Overview, cx);
        self.drawer = None;
        self.filters = monitor_query::TableFilters { run_id: Some(run), ..Default::default() };
        self.filters_changed(cx);
    }

    /// Esc: closes the topmost thing inside the view; false when there was nothing to close.
    pub fn close_top_layer(&mut self, cx: &mut Context<Self>) -> bool {
        if self.menu.take().is_some() {
            cx.notify();
            return true;
        }
        if self.tab == MonitorTab::Dashboards {
            if self.custom_form.take().is_some() {
                cx.notify();
                return true;
            }
            return self.dashboards.update(cx, |view, cx| view.close_top_layer(cx));
        }
        if self.tab == MonitorTab::AgentActivity {
            cx.notify();
            return self.custom_form.take().is_some() || self.activity.update(cx, |view, cx| view.close_top_layer(cx));
        }
        let closed = if self.confirm_clear {
            self.confirm_clear = false;
            true
        } else {
            self.export_menu.take().is_some() || self.custom_form.take().is_some() || self.drawer.take().is_some()
        };
        cx.notify();
        closed
    }

    fn set_range(&mut self, range: Range, cx: &mut Context<Self>) {
        if self.range != range {
            self.range = range;
            cx.emit(MonitorEvent::RangeChanged(range));
            self.dashboards.update(cx, |view, cx| view.set_range(range, cx));
            self.activity.update(cx, |view, cx| view.set_range(range, cx));
            self.filters_changed(cx);
        }
    }

    /// "Chart this value…" of a response: the panel form, filled in.
    pub(crate) fn chart_value(&mut self, request: String, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set_tab(MonitorTab::Dashboards, cx);
        self.dashboards.update(cx, |view, cx| view.chart_value(request, path, window, cx));
    }

    pub(crate) fn set_tab(&mut self, tab: MonitorTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.menu = None;
            self.drawer = None;
            self.show_tab(cx);
            cx.notify();
        }
    }
}
