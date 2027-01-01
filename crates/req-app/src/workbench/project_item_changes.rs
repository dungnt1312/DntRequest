//! What this panel did to the files and environments of its project, for the other panels that show it; and what such
//! news from another panel means here. Everybody else's changes (agents, other programs) are found by
//! `workspace_change_watcher`.

use super::Workbench;
use super::request_tab::ResponseState;
use super::settings_tab_view::SettingsView;
use super::tree_panel::retarget;
use gpui_kit::*;
use req_core::environment_moves::EnvironmentMove;
use req_core::item_path::ItemPath;
use req_core::name_match::same_name;

#[derive(Clone, Debug)]
pub(crate) enum ProjectItemChange {
    /// Renamed or moved; a collection is a top-level folder.
    Moved { from: ItemPath, to: ItemPath, is_folder: bool },
    Deleted { path: ItemPath, is_folder: bool },
    /// A request was saved.
    Written,
    EnvironmentRenamed { collection: String, from: String, to: String },
    EnvironmentDeleted { collection: String, name: String },
}

/// A tab that a project has only once, whatever panel it is in: two of them would write over each other, or hold two
/// connections, or send the same requests twice at once.
#[derive(Clone, Debug)]
pub(crate) enum SingleTab {
    Collection(String),
    /// Not the collection itself: `settings_of` tells them apart.
    Folder(ItemPath),
    WebSocket(ItemPath),
    Run(ItemPath),
}

/// The tabs that go with a deleted item: those without anything to lose. `tabs`: id, file, and whether it has to stay.
fn closed_by_delete<'a>(tabs: impl Iterator<Item = (u64, Option<&'a ItemPath>, bool)>, deleted: &ItemPath, is_folder: bool) -> Vec<u64> {
    tabs.filter(|(_, path, stays)| !stays && path.is_some_and(|path| retarget(path, deleted, deleted, is_folder).is_some())).map(|(id, ..)| id).collect()
}

impl SingleTab {
    /// Where the settings of a folder are, which may be the collection itself.
    pub(crate) fn settings_of(folder: &ItemPath) -> Self {
        if folder.parent().is_none() { Self::Collection(folder.collection().to_string()) } else { Self::Folder(folder.clone()) }
    }
}

impl Workbench {
    /// True when the environment used here is gone.
    pub(crate) fn follow_project_change(&mut self, change: &ProjectItemChange, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match change {
            ProjectItemChange::Moved { from, to, is_folder } => {
                if *is_folder {
                    self.tree_panel.update(cx, |tree, _| tree.move_fold_state(from, to));
                }
                self.retarget_tabs(from, to, *is_folder, window, cx);
            }
            ProjectItemChange::Deleted { path, is_folder } => {
                let tabs = self.tabs.iter().map(|tab| (tab.id, tab.path.as_ref(), tab.dirty || matches!(tab.response, ResponseState::Sending)));
                let closed = closed_by_delete(tabs, path, *is_folder);
                self.tabs.retain(|tab| !closed.contains(&tab.id));
                if self.active.is_some_and(|id| closed.contains(&id)) {
                    self.active = self.tabs.last().map(|tab| tab.id).or_else(|| self.settings_tabs.last().map(|tab| tab.id));
                }
                // Those with unsaved edits become drafts.
                self.apply_workspace_changes(window, cx);
            }
            ProjectItemChange::Written => self.apply_workspace_changes(window, cx),
            ProjectItemChange::EnvironmentRenamed { collection, from, to } => {
                self.follow_environment(collection, from, Some(to), cx);
            }
            ProjectItemChange::EnvironmentDeleted { collection, name } => return self.follow_environment(collection, name, None, cx),
        }
        false
    }

    /// True when the environment was in use here. One this panel follows already, after a click of the user, is not.
    pub(crate) fn follow_environment_move(&mut self, moved: &EnvironmentMove, cx: &mut Context<Self>) -> bool {
        let is_here = self.workspace().as_ref().is_some_and(|ws| ws.root() == moved.root);
        let another = moved.to.as_deref().is_none_or(|to| !same_name(to, &moved.from));
        is_here && self.follow_environment(&moved.collection, &moved.from, moved.to.as_deref(), cx) && another
    }

    pub(super) fn single_tab(&self, wanted: &SingleTab) -> Option<u64> {
        let is_it = |tab: &&super::settings_tab_view::SettingsTab| match (wanted, &tab.view) {
            (SingleTab::Collection(name), SettingsView::Collection(_)) => tab.collection == *name,
            (SingleTab::Folder(path), SettingsView::Folder(open, _)) | (SingleTab::WebSocket(path), SettingsView::WebSocket(open, _)) | (SingleTab::Run(path), SettingsView::Run(open, _)) => open == path,
            _ => false,
        };
        self.settings_tabs.iter().find(is_it).map(|tab| tab.id)
    }

    pub(crate) fn has_single_tab(&self, wanted: &SingleTab) -> bool {
        self.single_tab(wanted).is_some()
    }

    /// Opened here, or brought to the front. Ask for it with `WorkbenchEvent::OpenSingleTab`: another panel may have it.
    pub(crate) fn show_single_tab(&mut self, wanted: &SingleTab, window: &mut Window, cx: &mut Context<Self>) {
        self.opens += 1;
        self.method_menu_open = false;
        self.env_menu_open = false;
        if let Some(id) = self.single_tab(wanted) {
            return self.activate_tab(id, cx);
        }
        match wanted {
            SingleTab::Collection(name) => self.add_collection_settings(name, window, cx),
            SingleTab::Folder(path) => self.add_folder_settings(path, window, cx),
            SingleTab::WebSocket(path) => self.add_websocket(path, window, cx),
            SingleTab::Run(folder) => self.add_run(folder, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SingleTab, closed_by_delete};
    use req_core::item_path::ItemPath;

    fn path(text: &str) -> ItemPath {
        ItemPath::parse(text).unwrap()
    }

    #[test]
    fn a_collection_has_only_one_kind_of_settings_tab() {
        assert!(matches!(SingleTab::settings_of(&path("shop")), SingleTab::Collection(name) if name == "shop"));
        assert!(matches!(SingleTab::settings_of(&path("shop/auth")), SingleTab::Folder(folder) if folder == path("shop/auth")));
    }

    #[test]
    fn a_delete_closes_only_what_loses_nothing() {
        let (a, b, near) = (path("shop/auth/login"), path("shop/auth/me"), path("shop/authors"));
        let tabs = || [(1, Some(&a), false), (2, Some(&b), true), (3, None, false), (4, Some(&near), false), (5, Some(&a), false)].into_iter();
        assert_eq!(closed_by_delete(tabs(), &path("shop/auth"), true), [1, 5]);
        assert_eq!(closed_by_delete(tabs(), &a, false), [1, 5]);
        assert_eq!(closed_by_delete(tabs(), &b, false), Vec::<u64>::new());
        assert_eq!(closed_by_delete(tabs(), &path("shop"), true), [1, 4, 5]);
    }
}
