//! `AppRoot` side of the Monitor view: open / close / toggle it over the centre area and apply
//! what it asks for (remember the range, open a logged request).

use crate::app_root::AppRoot;
use crate::monitor_view::{MonitorEvent, MonitorPlace, MonitorTab, MonitorView, Range};
use gpui_kit::*;
use req_core::workspace_store::Workspace;

impl AppRoot {
    /// The view and its event wiring (called once from `AppRoot::new`).
    pub(crate) fn create_monitor(range: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Entity<MonitorView> {
        let log = crate::request_log_service::handle(cx);
        let range = Range::from_key(range);
        let view = cx.new(|cx| MonitorView::new(log, range, window, cx));
        cx.subscribe_in(&view, window, |root, _, event: &MonitorEvent, window, cx| match event {
            MonitorEvent::RangeChanged(range) => {
                root.prefs.monitor_range = Some(range.saved());
                root.save_prefs();
            }
            MonitorEvent::Open(project, place) => {
                // Closed since the row was drawn.
                let Some(workbench) = root.workbench_of(project, cx) else { return };
                root.close_monitor(window, cx);
                root.focus_workbench(&workbench, window, cx);
                workbench.update(cx, |workbench, cx| match place {
                    MonitorPlace::Request(path) => workbench.open_request(path, true, window, cx),
                    MonitorPlace::Settings(collection, part) => workbench.open_collection_settings(collection, Some(*part), window, cx),
                    MonitorPlace::Run(folder) => workbench.open_run_tab(folder, window, cx),
                });
            }
        })
        .detach();
        view
    }

    pub(crate) fn toggle_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.monitor_open { self.close_monitor(window, cx) } else { self.open_monitor(window, cx) }
    }

    /// On the project of the focused panel. It stays on it, or on the one the user picks there, while it is open.
    pub(crate) fn open_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workbench().read(cx).workspace();
        self.open_monitor_on(workspace, window, cx);
    }

    pub(crate) fn open_monitor_on(&mut self, workspace: Option<Workspace>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        self.close_approvals(window, cx);
        self.monitor.update(cx, |monitor, cx| monitor.show(workspace, cx));
        let focus = self.monitor.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.monitor_open = true;
        cx.notify();
    }

    pub(crate) fn open_agent_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_monitor(window, cx);
        self.monitor.update(cx, |monitor, cx| monitor.set_tab(MonitorTab::AgentActivity, cx));
    }

    pub(crate) fn close_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.monitor_open {
            self.monitor.update(cx, |monitor, cx| monitor.hide(cx));
            self.monitor_open = false;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// The workbench is hidden behind Monitor or Approvals: it comes back when another request is opened or
    /// when it needs to ask something (its windows live in it, the quit question included).
    pub(crate) fn follow_workbench(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workbench = self.workbench().read(cx);
        let (active, asking, opens) = (workbench.active, workbench.modal.is_some(), workbench.opens);
        let panel = self.panels.focused_mut();
        if asking || active != panel.seen_active_tab || opens != panel.seen_opens {
            panel.seen_opens = opens;
            panel.seen_active_tab = active;
            self.close_monitor(window, cx);
            self.close_approvals(window, cx);
            // It would cover what was opened, or the question.
            self.close_tree_drawer(cx);
        }
    }
}
