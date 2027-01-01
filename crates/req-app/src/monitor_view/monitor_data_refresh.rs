//! Keeping the Monitor view current: one background read at a time, a 2 s tick while shown,
//! further table pages on scroll, and "Clear log". While the table is scrolled away from the top
//! its rows are left alone, so nothing moves under the pointer; tiles and chart stay live.

use super::MonitorView;
use super::monitor_query::{PAGE_ROWS, load};
use gpui_kit::*;
use req_core::scheduled_check_store::list_checks;
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;
use std::time::Duration;

const TICK: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct RefreshState {
    /// The running tick; dropping it stops the refresh.
    tick: Option<Task<()>>,
    loading: bool,
    /// Something changed during a read: read again after it.
    again: bool,
    /// Bumped when range or filters change; an older read is thrown away.
    generation: u64,
    /// The next read replaces the table even when it is scrolled down.
    replace_rows: bool,
    /// Rows wanted in the table.
    limit: u32,
    /// The first row on screen is the newest one.
    at_top: bool,
}

impl MonitorView {
    /// The view is being shown: read now and keep reading.
    pub fn show(&mut self, workspace: Option<Workspace>, cx: &mut Context<Self>) {
        self.look_at(workspace);
        self.refresh.replace_rows = true;
        self.refresh.limit = self.refresh.limit.max(PAGE_ROWS);
        self.reload(cx);
        self.show_tab(cx);
        self.refresh.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    return;
                }
            }
        }));
    }

    pub(super) fn refresh_running(&self) -> bool {
        self.refresh.tick.is_some()
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.dashboards.update(cx, |view, _| view.hide());
        self.activity.update(cx, |view, _| view.hide());
        self.refresh.tick = None;
        self.menu = None;
        self.confirm_clear = false;
    }

    /// What a read under way brings is about something else by now.
    pub(super) fn drop_running_read(&mut self) {
        self.refresh.generation += 1;
    }

    pub(super) fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.drop_running_read();
        self.refresh.limit = PAGE_ROWS;
        self.refresh.replace_rows = true;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.reload(cx);
        cx.notify();
    }

    /// Called by the list with the rows it is about to draw.
    pub(super) fn on_rows_shown(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        self.refresh.at_top = range.start == 0;
        let near_end = range.end + 20 >= self.rows.len();
        let more = (self.rows.len() as u64) < self.data.total;
        // Only once the rows asked for have arrived.
        if near_end && more && self.rows.len() >= self.refresh.limit as usize {
            self.refresh.limit += PAGE_ROWS;
            self.refresh.replace_rows = true;
            self.reload(cx);
        }
    }

    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        if self.refresh.loading {
            self.refresh.again = true;
            return;
        }
        self.refresh.loading = true;
        self.refresh.again = false;
        let at_top = self.refresh.at_top || self.rows.is_empty();
        let replace = std::mem::take(&mut self.refresh.replace_rows);
        // Back at the top, the pages loaded further down are let go.
        if at_top && !replace {
            self.refresh.limit = PAGE_ROWS;
        }
        let rows = (replace || at_top).then_some(self.refresh.limit);
        let (log, range, filters, generation) = (self.log.clone(), self.range, self.filters.clone(), self.refresh.generation);
        let workspace = self.workspace.clone();
        let task = cx.background_spawn(async move {
            let log = log.open()?;
            let project = workspace.as_ref().map(ProjectKey::of);
            let mut snapshot = load(&log, project.as_ref(), range, &filters, rows, req_core::app_paths::now_ms()).map_err(|err| format!("{err:#}"))?;
            if let Some(ws) = workspace {
                snapshot.checks = list_checks(&ws).unwrap_or_default();
            }
            Ok(snapshot)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.refresh.loading = false;
                if generation == this.refresh.generation {
                    this.apply(result, cx);
                } else {
                    this.refresh.replace_rows = true;
                }
                if this.refresh.again {
                    this.reload(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply(&mut self, result: Result<super::monitor_query::Snapshot, String>, cx: &mut Context<Self>) {
        match result {
            Ok(mut snapshot) => {
                let rows = snapshot.rows.take();
                let changed = !self.loaded || self.error.is_some() || snapshot != self.data || rows.as_ref().is_some_and(|r| *r != self.rows);
                self.data = snapshot;
                if let Some(rows) = rows {
                    self.rows = rows;
                }
                self.loaded = true;
                self.error = None;
                if changed {
                    cx.notify();
                }
            }
            Err(error) => {
                self.loaded = true;
                self.error = Some(format!("Request log: {error}").into());
                cx.notify();
            }
        }
    }

    pub(super) fn clear_log(&mut self, cx: &mut Context<Self>) {
        self.confirm_clear = false;
        self.drawer = None;
        cx.notify();
        let (log, activity) = (self.log.clone(), self.clear_activity);
        let task = cx.background_spawn(async move {
            let log = log.open()?;
            log.clear().and_then(|()| if activity { log.clear_agent_activity() } else { Ok(()) }).map_err(|err| format!("{err:#}"))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.filters_changed(cx),
                    Err(error) => this.error = Some(format!("Couldn't clear the log: {error}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
