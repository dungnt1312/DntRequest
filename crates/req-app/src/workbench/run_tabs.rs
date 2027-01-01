//! Opening the Run tab of a folder: from the tree, or for what is in front.

use super::{SingleTab, Workbench};
use super::workbench_lookups::new_tab_id;
use super::run_tab::{RunTabEvent, RunView};
use super::settings_tab_view::{SettingsTab, SettingsView};
use super::workbench_events::WorkbenchEvent;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::item_path::ItemPath;

impl Workbench {
    pub(crate) fn open_run_tab(&mut self, folder: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        self.open_single_tab(SingleTab::Run(folder.clone()), window, cx);
    }

    pub(super) fn add_run(&mut self, folder: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let workbench = cx.weak_entity();
        let view = cx.new(|cx| RunView::new(workbench, ws, folder.clone(), window, cx));
        let id = new_tab_id();
        let sub = cx.subscribe_in(&view, window, |this, _, event: &RunTabEvent, window, cx| match event {
            RunTabEvent::OpenRequest(path) => this.open_request(path, false, window, cx),
            RunTabEvent::ShowInMonitor(run) => cx.emit(WorkbenchEvent::ShowRun(run.clone())),
        });
        self.settings_tabs.push(SettingsTab { id, collection: folder.collection().to_string(), view: SettingsView::Run(folder.clone(), view), _sub: sub });
        self.active = Some(id);
        self.state_changed(cx);
    }

    /// "Review" in Approvals: the Run tab with the environment the approval is about. That is the one
    /// selected in the panel, so a change of it is said.
    pub(crate) fn review_run(&mut self, folder: &ItemPath, environment: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_environment(folder.collection()) != environment {
            let name = environment.as_deref().unwrap_or("No environment").to_string();
            self.select_environment(folder.collection(), environment, cx);
            ui_toast::show(Toast::info(format!("Environment of {} is now: {name}", folder.collection())), cx);
        }
        self.open_run_tab(folder, window, cx);
    }

    /// The command: the folder under the tree cursor while the tree has the keyboard, else the
    /// folder of the open tab.
    pub(crate) fn open_run_of_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let of_tab = || match self.active_settings_tab() {
            Some(tab) => tab.folder(),
            None => self.active_tab()?.path.as_ref()?.parent(),
        };
        match self.tree_panel.read(cx).focused_folder(window, cx).or_else(of_tab) {
            Some(folder) => self.open_run_tab(&folder, window, cx),
            None => ui_toast::show(Toast::info("Open a request of the folder to run, or select the folder in the tree."), cx),
        }
    }

    /// "Send" while a Run tab is in front starts it. False when none is.
    pub(super) fn start_active_run(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((view, collection)) = self.active_settings_tab().and_then(|tab| match &tab.view {
            SettingsView::Run(_, view) => Some((view.clone(), tab.collection.clone())),
            _ => None,
        }) else {
            return false;
        };
        let environment = self.selected_environment(&collection);
        view.update(cx, |view, cx| view.start(environment, None, cx));
        true
    }
}
