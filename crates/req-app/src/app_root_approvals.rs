//! `AppRoot` side of the Approvals view: open / close / toggle it over the centre area, like Monitor, and go
//! where its "Review" buttons lead.

use crate::app_root::AppRoot;
use crate::approvals_view::{ApprovalsEvent, ApprovalsView, ReviewPlace};
use crate::monitor_view::MonitorTab;
use crate::workbench::{SettingsPart, SingleTab};
use gpui_kit::*;

impl AppRoot {
    /// The view and its event wiring (called once from `AppRoot::new`).
    pub(crate) fn create_approvals(window: &mut Window, cx: &mut Context<Self>) -> Entity<ApprovalsView> {
        let view = cx.new(ApprovalsView::new);
        // The header counts its list.
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&view, window, |root, _, event: &ApprovalsEvent, window, cx| root.review(event.clone(), window, cx)).detach();
        view
    }

    /// Always in the project of the row.
    fn review(&mut self, event: ApprovalsEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ApprovalsEvent { project, place } = event;
        let Some(workbench) = self.go_to_project(&project, window, cx) else { return };
        self.close_approvals(window, cx);
        let monitor_tab = match place {
            ReviewPlace::Captures(path) => return workbench.update(cx, |workbench, cx| workbench.review_captures(&path, window, cx)),
            ReviewPlace::RequestHooks(path) => return workbench.update(cx, |workbench, cx| workbench.review_request_hooks(&path, window, cx)),
            ReviewPlace::FolderHooks(folder) => return self.open_settings_at(self.panels.focused_id(), &folder, Some(SettingsPart::Hooks), window, cx),
            ReviewPlace::Request(path) => return workbench.update(cx, |workbench, cx| workbench.open_request(&path, true, window, cx)),
            ReviewPlace::Run(folder, environment) => {
                // Its environment is chosen in the panel that has the Run tab, or gets it.
                let workbench = self.workbench_with(&project.key(), &SingleTab::Run(folder.clone()), cx).unwrap_or(workbench);
                self.focus_workbench(&workbench, window, cx);
                return workbench.update(cx, |workbench, cx| workbench.review_run(&folder, environment, window, cx));
            }
            ReviewPlace::CollectionSettings(collection, part) => return workbench.update(cx, |workbench, cx| workbench.open_collection_settings(&collection, Some(part), window, cx)),
            ReviewPlace::Checks => MonitorTab::Overview,
            ReviewPlace::Dashboards => MonitorTab::Dashboards,
        };
        let workspace = workbench.read(cx).workspace();
        self.open_monitor_on(workspace, window, cx);
        self.monitor.update(cx, |monitor, cx| monitor.set_tab(monitor_tab, cx));
    }

    pub(crate) fn toggle_approvals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.approvals_open {
            return self.close_approvals(window, cx);
        }
        // A window of the workbench waits for an answer and would be hidden.
        if self.workbench().read(cx).has_modal() {
            return;
        }
        self.close_settings(window, cx);
        self.close_monitor(window, cx);
        self.approvals_open = true;
        let focus = self.approvals.read(cx).focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn close_approvals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.approvals_open {
            self.approvals_open = false;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }
}
