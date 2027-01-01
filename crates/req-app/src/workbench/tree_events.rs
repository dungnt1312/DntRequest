//! What the workbench does when the tree asks or reports: open, create, duplicate, delete to the
//! trash (with "Undo") and keeping open tabs on the right file after a rename or move.

use super::modals::NamePurpose;
use super::request_tab::{RequestTab, ResponseState, Section};
use super::tree_panel::{TreeEvent, TreePanel, ambiguous_folder, retarget};
use super::{ProjectItemChange, Workbench, WorkbenchEvent};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::workspace_search::SearchField;
use req_core::workspace_store::Workspace;
use req_core::workspace_trash::{TrashEntry, move_to_trash, prune_trash, restore};

/// "Undo" stays on screen this long.
pub(super) const UNDO_STAYS: std::time::Duration = std::time::Duration::from_secs(10);
/// Trash entries older than this are deleted for good at start-up.
const TRASH_KEEP_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Tabs a delete closed, and which of them was on screen.
pub(super) struct ClosedTabs {
    tabs: Vec<RequestTab>,
    active: Option<u64>,
}

pub(super) fn prune_old_trash(ws: Workspace, cx: &App) {
    cx.background_spawn(async move {
        if let Err(err) = prune_trash(&ws, TRASH_KEEP_MS) {
            req_core::error_log::note_error("couldn't prune the trash", err.as_ref());
        }
    })
    .detach();
}

impl Workbench {
    pub(super) fn on_tree_event(&mut self, _: &Entity<TreePanel>, event: &TreeEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TreeEvent::OpenRequest(path) => self.preview_request(path, window, cx),
            TreeEvent::KeepRequest(path) => self.open_request(path, false, window, cx),
            TreeEvent::OpenExample { path, label } => self.open_example(path, label, window, cx),
            TreeEvent::OpenHit { path, field } => self.open_search_hit(path, *field, window, cx),
            TreeEvent::OpenDraft(doc) => self.open_draft(doc.clone(), window, cx),
            TreeEvent::NewDraft => self.open_draft(req_core::request_model::RequestDoc::new_inheriting(), window, cx),
            TreeEvent::NewRequest { parent } => self.open_name_prompt(NamePurpose::NewRequest { parent: parent.clone() }, "", window, cx),
            TreeEvent::NewWebSocket { parent } => self.open_name_prompt(NamePurpose::NewWebSocket { parent: parent.clone() }, "", window, cx),
            TreeEvent::NewFolder { parent } => self.open_name_prompt(NamePurpose::NewFolder { parent: parent.clone() }, "", window, cx),
            TreeEvent::Import => self.open_import(window, cx),
            TreeEvent::Export(collection) => self.export_collection(collection, cx),
            TreeEvent::Settings(folder, part) => self.open_settings(folder, *part, window, cx),
            TreeEvent::RunFolder(path) => self.open_run_tab(path, window, cx),
            TreeEvent::ScheduleCheck { path, is_folder } => self.open_check_dialog(path.clone(), *is_folder, window, cx),
            TreeEvent::Duplicate(path) => self.duplicate_request(path, window, cx),
            TreeEvent::Delete { path, is_folder } => self.trash_item(path, *is_folder, cx),
            TreeEvent::Renamed { from, to, is_folder } | TreeEvent::Moved { from, to, is_folder } => {
                self.retarget_tabs(from, to, *is_folder, window, cx);
                cx.emit(WorkbenchEvent::ProjectItems(ProjectItemChange::Moved { from: from.clone(), to: to.clone(), is_folder: *is_folder }));
            }
            // Only remembered: no notify, so the editor is not redrawn.
            TreeEvent::ExpandChanged => cx.emit(WorkbenchEvent::StateChanged),
        }
    }

    /// Opens a workspace search result on the section holding the match.
    fn open_search_hit(&mut self, path: &ItemPath, field: SearchField, window: &mut Window, cx: &mut Context<Self>) {
        self.open_request(path, false, window, cx);
        let section = match field {
            SearchField::Param => Section::Params,
            SearchField::Header => Section::Headers,
            SearchField::Auth => Section::Auth,
            SearchField::Body => Section::Body,
            SearchField::Docs => Section::Docs,
            SearchField::Name | SearchField::Url => return,
        };
        if let Some(tab) = self.active.and_then(|id| self.tab_mut(id)).filter(|t| t.path.as_ref() == Some(path)) {
            tab.section = section;
            cx.notify();
        }
    }

    pub(super) fn retarget_tabs(&mut self, from: &ItemPath, to: &ItemPath, is_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            if let Some(moved) = tab.path.as_ref().and_then(|path| retarget(path, from, to, is_folder)) {
                tab.path = Some(moved);
            }
        }
        // A collection is a top-level folder. Its settings ask for the environment chosen here.
        if is_folder && from.parent().is_none() && to.parent().is_none() {
            req_core::panel_environment_choices::rename_choice(&mut self.env_choice, from.as_str(), to.as_str());
        }
        self.retarget_extra_tabs(from, to, is_folder, window, cx);
        self.state_changed(cx);
    }

    /// Moves to the trash without asking; the toast offers "Undo".
    fn trash_item(&mut self, path: &ItemPath, is_folder: bool, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        if let Some(problem) = ambiguous_folder(&ws, path, is_folder) {
            return ui_toast::show(Toast::error(problem), cx);
        }
        let entry = match move_to_trash(&ws, path) {
            Ok(entry) => entry,
            Err(err) => return ui_toast::show(Toast::error(format!("Couldn't delete: {err:#}")), cx),
        };
        let deleted = |tab: &RequestTab| tab.path.as_ref().is_some_and(|p| retarget(p, path, path, entry.is_folder).is_some());
        let (closed, open): (Vec<_>, Vec<_>) = std::mem::take(&mut self.tabs).into_iter().partition(deleted);
        self.tabs = open;
        let active = self.active.filter(|id| closed.iter().any(|t| t.id == *id));
        if active.is_some() {
            self.active = self.tabs.last().map(|t| t.id);
        }
        self.method_menu_open = false;
        self.deleted_tabs.insert(entry.id.clone(), ClosedTabs { tabs: closed, active });
        cx.emit(WorkbenchEvent::ProjectItems(ProjectItemChange::Deleted { path: path.clone(), is_folder: entry.is_folder }));
        let this = cx.entity().downgrade();
        let toast = Toast::success(format!("Deleted {}", path.name())).lasting(UNDO_STAYS).action("Undo", move |_, cx| {
            this.update(cx, |this, cx| this.undo_delete(&entry, cx)).ok();
        });
        ui_toast::show(toast, cx);
        self.reload_lists(cx);
        self.state_changed(cx);
    }

    fn undo_delete(&mut self, entry: &TrashEntry, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let restored = match restore(&ws, entry) {
            Ok(path) => path,
            Err(err) => return ui_toast::show(Toast::error(format!("Couldn't undo: {err:#}")), cx),
        };
        if let Some(closed) = self.deleted_tabs.remove(&entry.id) {
            // The same tabs come back, with their unsaved edits.
            for mut tab in closed.tabs {
                tab.path = tab.path.as_ref().and_then(|p| retarget(p, &entry.path, &restored, entry.is_folder));
                // A send in flight when the tab closed was dropped.
                if matches!(tab.response, ResponseState::Sending) {
                    tab.response = ResponseState::Empty;
                }
                if closed.active == Some(tab.id) {
                    self.active = Some(tab.id);
                }
                self.tabs.push(tab);
            }
        }
        self.tree_panel.update(cx, |tree, cx| tree.select(restored.clone(), entry.is_folder, cx));
        if restored != entry.path {
            ui_toast::show(Toast::info(format!("Restored as {restored}")), cx);
        }
        self.reload_lists(cx);
        self.state_changed(cx);
    }
}
