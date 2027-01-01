//! Open settings, runs and WebSockets go with their folder or file when it is renamed or moved.

use super::Workbench;
use super::settings_tab_view::SettingsView;
use super::tree_panel::retarget;
use gpui_kit::*;
use req_core::item_path::ItemPath;

impl Workbench {
    /// An item was renamed or moved: its tab and those of what is inside it follow.
    pub(crate) fn retarget_extra_tabs(&mut self, from: &ItemPath, to: &ItemPath, is_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        for index in 0..self.settings_tabs.len() {
            let tab = &self.settings_tabs[index];
            let moved = match &tab.view {
                SettingsView::Collection(_) => tab.folder().filter(|folder| folder == from && is_folder).map(|_| to.clone()),
                SettingsView::Folder(path, _) | SettingsView::Run(path, _) => retarget(path, from, to, true).filter(|_| is_folder),
                SettingsView::WebSocket(path, _) => retarget(path, from, to, is_folder),
            };
            let Some(moved) = moved else { continue };
            let is_collection = moved.parent().is_none();
            if matches!((&tab.view, is_collection), (SettingsView::Collection(_), false) | (SettingsView::Folder(..), true)) {
                self.change_kind(index, moved, window, cx);
                continue;
            }
            let tab = &mut self.settings_tabs[index];
            tab.collection = moved.collection().to_string();
            match &mut tab.view {
                SettingsView::Collection(view) => view.update(cx, |view, cx| view.set_collection(moved.collection().to_string(), cx)),
                SettingsView::Folder(path, view) => {
                    *path = moved.clone();
                    view.update(cx, |view, cx| view.set_path(moved, cx));
                }
                SettingsView::Run(path, view) => {
                    *path = moved.clone();
                    view.update(cx, |view, cx| view.set_folder(moved, cx));
                }
                SettingsView::WebSocket(path, view) => {
                    *path = moved.clone();
                    view.update(cx, |view, cx| view.set_path(moved, cx));
                }
            }
        }
    }

    /// A folder was moved to the top, or a collection into another one: the same tab goes on as the other kind, with the
    /// hooks that were typed and not saved.
    fn change_kind(&mut self, index: usize, folder: ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.settings_tabs[index];
        let (id, view) = match &tab.view {
            SettingsView::Folder(_, view) => (tab.id, view.clone()),
            SettingsView::Collection(view) => (tab.id, view.read(cx).shared.clone()),
            _ => return,
        };
        let part = view.read(cx).part;
        view.update(cx, |view, cx| view.set_path(folder.clone(), cx));
        if let Some(tab) = self.settings_tab(id, folder, view, window, cx) {
            match &tab.view {
                SettingsView::Collection(view) => view.update(cx, |view, cx| view.show(part, window, cx)),
                SettingsView::Folder(_, view) => view.update(cx, |view, cx| view.show(part, cx)),
                _ => {}
            }
            self.settings_tabs[index] = tab;
        }
    }
}
