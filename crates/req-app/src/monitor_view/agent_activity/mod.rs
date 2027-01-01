//! The Agent activity tab of Monitor: every tool call the AI chat and MCP agents made, with who, what, on
//! which item and how it ended. The calls of one chat turn stand together under a line that can undo
//! the turn; a change of an MCP agent is undone from its drawer. Only the user sees this: no tool reads it.

mod activity_drawer;
mod activity_filters;
mod activity_table;
mod activity_text;
mod activity_undo;

pub(crate) use activity_text::start_of_today;

use super::MonitorPlace;
use super::monitor_range::Range;
use crate::chat_sidebar::ChatSidebar;
use crate::design_tokens::{space, tokens};
use crate::request_log_service::LogHandle;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::agent_activity_log::{ActivityFilter, ActivityRow};
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;
use std::time::Duration;

const TICK: Duration = Duration::from_secs(2);
const PAGE_ROWS: u32 = 300;

pub enum ActivityEvent {
    OpenLogRow(i64),
    ShowRun(String),
    /// In a panel that shows this project.
    Open(ProjectKey, MonitorPlace),
    /// Those of this project.
    OpenDashboards(Workspace),
}

impl EventEmitter<ActivityEvent> for ActivityView {}

/// A line of the table.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    /// Above the calls of a chat turn: index of its newest call, and how many are shown.
    Turn(usize, usize),
    Call(usize),
}

#[derive(Default)]
struct Filters {
    caller: Option<&'static str>,
    group: Option<&'static str>,
    outcome: Option<&'static str>,
}

impl Filters {
    fn is_empty(&self) -> bool {
        self.caller.is_none() && self.group.is_none() && self.outcome.is_none()
    }
}

pub struct ActivityView {
    log: LogHandle,
    range: Range,
    /// Told by the Monitor view.
    pub(super) width: f32,
    /// The project it is about; `None` = all of them.
    project: Option<ProjectKey>,
    chat: Option<WeakEntity<ChatSidebar>>,
    filters: Filters,
    rows: Vec<ActivityRow>,
    lines: Vec<Line>,
    total: u64,
    limit: u32,
    loaded: bool,
    loading: bool,
    again: bool,
    error: Option<SharedString>,
    scroll: UniformListScrollHandle,
    drawer: Option<activity_drawer::Drawer>,
    tick: Option<Task<()>>,
}

/// Newest first; the calls of a chat turn stay together where its newest one is.
fn grouped(rows: &[ActivityRow]) -> Vec<Line> {
    let turn_of = |row: &ActivityRow| (row.caller == "chat").then(|| row.journal.clone().zip(row.turn)).flatten();
    let mut calls: std::collections::HashMap<(String, u64), Vec<usize>> = Default::default();
    for (index, row) in rows.iter().enumerate() {
        if let Some(turn) = turn_of(row) {
            calls.entry(turn).or_default().push(index);
        }
    }
    let mut lines = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        match turn_of(row) {
            None => lines.push(Line::Call(index)),
            Some(turn) => {
                // Taken out by the first one.
                if let Some(calls) = calls.remove(&turn) {
                    lines.push(Line::Turn(index, calls.len()));
                    lines.extend(calls.into_iter().map(Line::Call));
                }
            }
        }
    }
    lines
}

impl ActivityView {
    pub fn new(log: LogHandle, range: Range) -> Self {
        Self {
            log,
            range,
            width: 1000.,
            project: None,
            chat: None,
            filters: Default::default(),
            rows: Vec::new(),
            lines: Vec::new(),
            total: 0,
            limit: PAGE_ROWS,
            loaded: false,
            loading: false,
            again: false,
            error: None,
            scroll: UniformListScrollHandle::new(),
            drawer: None,
            tick: None,
        }
    }

    pub fn set_chat(&mut self, chat: WeakEntity<ChatSidebar>) {
        self.chat = Some(chat);
    }

    pub fn show(&mut self, workspace: Option<Workspace>, cx: &mut Context<Self>) {
        let project = workspace.as_ref().map(ProjectKey::of);
        if self.project != project {
            self.project = project;
            (self.rows, self.lines, self.total, self.loaded, self.drawer) = (Vec::new(), Vec::new(), 0, false, None);
            self.limit = PAGE_ROWS;
        }
        self.reload(cx);
        self.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    return;
                }
            }
        }));
    }

    pub fn hide(&mut self) {
        self.tick = None;
    }

    pub fn set_range(&mut self, range: Range, cx: &mut Context<Self>) {
        self.range = range;
        if self.tick.is_some() {
            self.changed(cx);
        }
    }

    /// Esc; false when there was nothing to close.
    pub fn close_top_layer(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.drawer.take().is_some()
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.limit = PAGE_ROWS;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.reload(cx);
        cx.notify();
    }

    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.again = true;
            return;
        }
        (self.loading, self.again) = (true, false);
        let (from, to) = self.range.window(req_core::app_paths::now_ms());
        let list = |choice: Option<&str>| choice.into_iter().map(String::from).collect();
        let filter = ActivityFilter { project: self.project.clone(), with_unassigned: true, from_ms: Some(from), to_ms: Some(to), callers: list(self.filters.caller), groups: list(self.filters.group), outcomes: list(self.filters.outcome) };
        let (log, limit) = (self.log.clone(), self.limit);
        let task = cx.background_spawn(async move {
            let log = log.open()?;
            log.agent_activity(&filter, limit).and_then(|rows| Ok((rows, log.count_agent_activity(&filter)?))).map_err(|err| format!("{err:#}"))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    // Filters changed meanwhile: the next read has the answer.
                    Ok(_) if this.again => {}
                    Ok((rows, total)) => {
                        if !this.loaded || this.error.is_some() || rows != this.rows || total != this.total {
                            this.lines = grouped(&rows);
                            (this.rows, this.total) = (rows, total);
                            cx.notify();
                        }
                        (this.loaded, this.error) = (true, None);
                    }
                    Err(error) => {
                        (this.loaded, this.error) = (true, Some(format!("Agent activity: {error}").into()));
                        cx.notify();
                    }
                }
                if this.again {
                    this.reload(cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        v_flex()
            .size_full()
            .gap(space::MD)
            .child(self.render_filters(cx))
            .children(self.error.clone().map(|error| div().flex_none().text_color(tk.danger).child(error)))
            .child(self.render_table(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Line, grouped};
    use req_core::agent_activity_log::ActivityRow;

    #[test]
    fn calls_of_a_chat_turn_stand_together() {
        let chat = |turn| ActivityRow { caller: "chat".into(), journal: Some("a".into()), turn: Some(turn), ..Default::default() };
        let mcp = ActivityRow { caller: "mcp".into(), journal: Some("a".into()), turn: Some(2), ..Default::default() };
        let rows = [chat(2), mcp, chat(2), chat(1)];
        assert_eq!(grouped(&rows), [Line::Turn(0, 2), Line::Call(0), Line::Call(2), Line::Call(1), Line::Turn(3, 1), Line::Call(3)]);
    }
}
