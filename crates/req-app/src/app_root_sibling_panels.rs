//! Several panels on one project stay in step: what one of them did to a file or an environment is told to the others at
//! once, before their change watcher takes a moved file for a deleted one; and what may be open only once in a project
//! is shown where it is.

use crate::app_root::AppRoot;
use crate::ui::ui_toast::{self, Toast};
use crate::workbench::{ProjectItemChange, SettingsPart, SingleTab, Workbench};
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::item_path::ItemPath;
use req_core::project_ref::ProjectKey;

impl AppRoot {
    /// The other workbenches with the project of panel `id`.
    pub(crate) fn siblings(&self, id: EditorPanelId, cx: &App) -> Vec<Entity<Workbench>> {
        let project_of = |workbench: &Entity<Workbench>| workbench.read(cx).workspace().as_ref().map(ProjectKey::of);
        let Some(project) = self.panels.get(id).and_then(|panel| project_of(&panel.workbench)) else { return Vec::new() };
        self.panels.iter().filter(|panel| panel.id != id && project_of(&panel.workbench).as_ref() == Some(&project)).map(|panel| panel.workbench.clone()).collect()
    }

    pub(crate) fn tell_siblings(&self, id: EditorPanelId, change: &ProjectItemChange, window: &mut Window, cx: &mut Context<Self>) {
        let mut lost_environment = false;
        for sibling in self.siblings(id, cx) {
            lost_environment |= sibling.update(cx, |workbench, cx| workbench.follow_project_change(change, window, cx));
        }
        if let (true, ProjectItemChange::EnvironmentDeleted { collection, name }) = (lost_environment, change) {
            ui_toast::show(Toast::info(format!("Environment {name} of {collection} was deleted. Another panel used it and has no environment now.")), cx);
        }
    }

    /// The workbench that has this tab of the project open.
    pub(crate) fn workbench_with(&self, project: &ProjectKey, tab: &SingleTab, cx: &App) -> Option<Entity<Workbench>> {
        let has_it = |workbench: &Workbench| workbench.project_key() == *project && workbench.has_single_tab(tab);
        self.panels.iter().find(|panel| has_it(panel.workbench.read(cx))).map(|panel| panel.workbench.clone())
    }

    /// Panel `id` wants to show `tab`: the panel that has it already does, else this one.
    pub(crate) fn open_single_tab(&mut self, id: EditorPanelId, tab: &SingleTab, window: &mut Window, cx: &mut Context<Self>) {
        let workbench = self.panel_for(id, tab, window, cx);
        workbench.update(cx, |workbench, cx| workbench.show_single_tab(tab, window, cx));
    }

    /// The settings of `folder`, turned to `part`.
    pub(crate) fn open_settings_at(&mut self, id: EditorPanelId, folder: &ItemPath, part: Option<SettingsPart>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = SingleTab::settings_of(folder);
        let workbench = self.panel_for(id, &tab, window, cx);
        workbench.update(cx, |workbench, cx| workbench.show_settings(&tab, part, window, cx));
    }

    /// Where `tab` is open, brought to the front, or panel `id`.
    fn panel_for(&mut self, id: EditorPanelId, tab: &SingleTab, window: &mut Window, cx: &mut Context<Self>) -> Entity<Workbench> {
        let has_it = self.siblings(id, cx).into_iter().find(|sibling| sibling.read(cx).has_single_tab(tab));
        match has_it {
            Some(sibling) => {
                self.focus_workbench(&sibling, window, cx);
                sibling
            }
            None => self.panels.get(id).map(|panel| panel.workbench.clone()).unwrap_or_else(|| self.workbench().clone()),
        }
    }
}
