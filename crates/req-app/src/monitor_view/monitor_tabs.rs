//! The tabs of the Monitor view other than Overview: showing them, and going from one to another.

use super::agent_activity::{ActivityEvent, ActivityView};
use super::{MonitorEvent, MonitorTab, MonitorView};
use crate::chat_sidebar::ChatSidebar;
use gpui_kit::*;
use req_core::agent_activity_log::ActivityRow;

impl MonitorView {
    /// Only the tab on screen reads its data.
    pub(super) fn show_tab(&mut self, cx: &mut Context<Self>) {
        let (tab, workspace) = (self.tab, self.workspace.clone());
        self.dashboards.update(cx, |view, cx| if tab == MonitorTab::Dashboards { view.show(workspace.clone(), cx) } else { view.hide() });
        self.activity.update(cx, |view, cx| if tab == MonitorTab::AgentActivity { view.show(workspace, cx) } else { view.hide() });
    }

    /// The chat whose turns can be undone from the activity log.
    pub(crate) fn set_chat(&mut self, chat: WeakEntity<ChatSidebar>, cx: &mut Context<Self>) {
        self.activity.update(cx, |view, _| view.set_chat(chat));
        // Its drawer is drawn here.
        cx.observe(&self.activity, |_, _, cx| cx.notify()).detach();
    }

    pub(super) fn on_activity_event(&mut self, _: &Entity<ActivityView>, event: &ActivityEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ActivityEvent::OpenLogRow(id) => {
                self.set_tab(MonitorTab::Overview, cx);
                self.open_drawer(*id, window, cx);
            }
            ActivityEvent::ShowRun(run) => self.show_run(run.clone(), cx),
            ActivityEvent::Open(project, place) => cx.emit(MonitorEvent::Open(project.clone(), place.clone())),
            ActivityEvent::OpenDashboards(workspace) => {
                self.choose_project(Some(workspace.clone()), cx);
                self.set_tab(MonitorTab::Dashboards, cx);
            }
        }
    }

    pub(super) fn show_activity_of(&mut self, row: ActivityRow, cx: &mut Context<Self>) {
        self.set_tab(MonitorTab::AgentActivity, cx);
        self.activity.update(cx, |view, cx| view.show_call(row, cx));
    }
}
