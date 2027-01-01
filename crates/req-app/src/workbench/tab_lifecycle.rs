//! Opening, showing, editing and closing request tabs. A single click in the tree uses one
//! reusable "preview" tab (italic); a double click or the first edit keeps it.

use super::request_tab::RequestTab;
use super::{TableKind, Workbench, modals};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::request_model::{AuthConfig, RequestDoc};

/// The untouched draft `doc` started from: inheriting auth is not an edit of its own.
pub(super) fn empty_like(doc: &RequestDoc) -> RequestDoc {
    if doc.auth == AuthConfig::Inherit { RequestDoc::new_inheriting() } else { RequestDoc::default() }
}

impl Workbench {
    pub(super) fn state_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_environment(cx);
        self.scroll_to_active_tab();
        self.suggest = None;
        self.hover = None;
        cx.emit(super::WorkbenchEvent::StateChanged);
        cx.notify();
        self.schedule_draft_save(cx);
    }

    /// Opens `path` in a kept tab (or shows its tab when already open).
    pub(crate) fn open_request(&mut self, path: &ItemPath, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(path, false, focus, window, cx);
    }

    /// Single click in the tree: shown in the preview tab, which the next one reuses.
    pub(crate) fn preview_request(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(path, true, false, window, cx);
    }

    fn open_tab(&mut self, path: &ItemPath, preview: bool, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.opens += 1;
        if self.workspace.as_ref().is_some_and(|ws| ws.is_websocket(path)) {
            return self.open_websocket(path, window, cx);
        }
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.path.as_ref() == Some(path)) {
            tab.preview &= preview;
            self.active = Some(tab.id);
            return self.state_changed(cx);
        }
        let Some(ws) = &self.workspace else { return };
        match ws.read_request(path) {
            Ok(doc) => {
                let mut tab = self.build_tab(Some(path.clone()), doc, window, cx);
                tab.preview = preview;
                self.find_waiting_captures(&mut tab);
                if focus {
                    tab.url.update(cx, |url, cx| url.focus(window, cx));
                }
                self.active = Some(tab.id);
                let reused = self.tabs.iter().position(|t| preview && t.preview && !t.dirty);
                match reused {
                    Some(index) => self.tabs[index] = tab,
                    None => self.tabs.push(tab),
                }
                self.state_changed(cx);
            }
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
    }

    pub(crate) fn keep_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(id).filter(|t| t.preview) {
            tab.preview = false;
            cx.notify();
        }
    }

    /// Ctrl+T: an unsaved draft (also used for history entries and pasted cURL).
    pub fn open_draft(&mut self, doc: RequestDoc, window: &mut Window, cx: &mut Context<Self>) {
        let mut tab = self.build_tab(None, doc, window, cx);
        // A draft with content is worth a "save?" dot; an empty one is not.
        tab.saved = empty_like(&tab.to_doc(cx));
        tab.dirty = tab.to_doc(cx) != tab.saved;
        tab.url.update(cx, |url, cx| url.focus(window, cx));
        self.active = Some(tab.id);
        self.tabs.push(tab);
        self.state_changed(cx);
    }

    /// Removes the tab (the caller has dealt with unsaved edits).
    pub(crate) fn close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.close_settings_tab(id, cx) {
            return;
        }
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        self.remember_closed(index, cx);
        self.remove_tab(index);
        self.state_changed(cx);
        self.tell_if_last(cx);
    }

    /// Its neighbour comes to the front if it was there.
    pub(super) fn remove_tab(&mut self, index: usize) -> RequestTab {
        let tab = self.tabs.remove(index);
        if self.active == Some(tab.id) {
            let neighbour = self.tabs.get(index.min(self.tabs.len().saturating_sub(1))).map(|t| t.id);
            self.active = neighbour.or_else(|| self.settings_tabs.last().map(|t| t.id));
        }
        self.method_menu_open = false;
        tab
    }

    /// Why "Close panel" would lose something.
    pub(crate) fn may_close_all(&self, cx: &App) -> Result<(), SharedString> {
        let unsaved = self.tabs.iter().filter(|t| t.dirty).count();
        if unsaved > 0 {
            return Err(format!("{unsaved} tab(s) with unsaved edits. Save, close or move them first.").into());
        }
        if self.has_unsaved_settings(cx) {
            return Err("Hooks or variables of a folder or collection are not saved yet. Save them or close their settings tab first.".into());
        }
        if self.settings_tabs.iter().any(|t| t.is_running(cx)) {
            return Err("A run is still going on. Wait for it or stop it first.".into());
        }
        Ok(())
    }

    /// Of a folder or collection; those of a request are kept as drafts with it.
    fn has_unsaved_settings(&self, cx: &App) -> bool {
        self.settings_tabs.iter().any(|tab| tab.has_unsaved(cx))
    }

    pub(crate) fn close_all_tabs(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).chain(self.settings_tabs.iter().map(|t| t.id)).collect();
        ids.into_iter().for_each(|id| self.close_tab(id, cx));
    }

    pub fn close_active_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.active {
            self.request_close_tab(id, cx);
        }
    }

    /// Closes a clean tab at once; a tab with unsaved edits asks first.
    pub(crate) fn request_close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.tab(id).is_some_and(|t| t.dirty) || self.settings_tabs.iter().any(|t| t.id == id && t.has_unsaved(cx)) {
            self.modal = Some(modals::Modal::ConfirmDiscard(modals::Discard::Tab(id)));
            cx.notify();
        } else {
            self.close_tab(id, cx);
        }
    }

    /// "Close tab" again while it asks about unsaved edits: closes it (Ctrl+Shift+T brings it back).
    pub(crate) fn confirm_pending_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(modals::Modal::ConfirmDiscard(modals::Discard::Tab(id))) = self.modal else { return false };
        self.modal = None;
        self.close_tab(id, cx);
        true
    }

    /// The window is closing. Unsaved edits are kept as drafts; only when they cannot be written
    /// is the owner asked (closing again then quits).
    pub fn confirm_quit(&mut self, cx: &mut Context<Self>) -> bool {
        self.flush_settings(cx);
        let asked = matches!(self.modal, Some(modals::Modal::ConfirmDiscard(modals::Discard::Quit)));
        match self.save_drafts(cx) {
            // No draft holds these.
            Ok(()) if !asked && self.has_unsaved_settings(cx) => {
                self.modal = Some(modals::Modal::ConfirmDiscard(modals::Discard::Quit));
                cx.notify();
                false
            }
            Ok(()) => true,
            Err(_) if asked || !self.tabs.iter().any(|t| t.dirty) => true,
            Err(err) => {
                ui_toast::show(Toast::error(format!("{err:#}")), cx);
                self.modal = Some(modals::Modal::ConfirmDiscard(modals::Discard::Quit));
                cx.notify();
                false
            }
        }
    }

    /// Before another workspace takes this one's place: nothing may be lost or left half done.
    pub(crate) fn prepare_to_leave(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(!self.tabs.iter().any(|t| matches!(t.response, super::request_tab::ResponseState::Sending)), "A request is still being sent. Wait for it or cancel it first.");
        anyhow::ensure!(!self.has_unsaved_settings(cx), "Hooks or variables of a folder or collection are not saved yet. Save them or close their settings tab first.");
        self.flush_settings(cx);
        self.save_drafts(cx)?;
        self.release_drafts()
    }

    pub(crate) fn activate_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        self.active = Some(id);
        self.method_menu_open = false;
        self.state_changed(cx);
    }

    /// Any input of the tab changed: keep the trailing empty rows and the dirty dot right.
    pub(crate) fn on_tab_edited(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let mut tab = self.tabs.remove(index);
        for kind in [TableKind::Params, TableKind::Headers, TableKind::Form] {
            Self::ensure_trailing_row(id, kind, Self::table_mut(&mut tab, kind), window, cx);
        }
        Self::follow_url(&mut tab, window, cx);
        Self::ensure_trailing_part(id, &mut tab.parts, window, cx);
        Self::ensure_trailing_rules(&mut tab, window, cx);
        tab.dirty = tab.to_doc(cx) != tab.saved;
        tab.preview &= !tab.dirty;
        tab.body_marked = false;
        self.tabs.insert(index, tab);
        cx.notify();
        self.schedule_draft_save(cx);
    }
}
