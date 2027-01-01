//! What the keyboard does with tabs: move between them, reopen a closed one, save them all,
//! switch the request section, focus the URL.

use super::modals::NamePurpose;
use super::tab_lifecycle::empty_like;
use super::request_tab::{RequestTab, ResponseState, Section};
use super::{Workbench, closed_tabs::ClosedTab};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::item_path::ItemPath;

/// The tab `step` places after `current`, wrapping around.
fn cycled(current: usize, step: isize, len: usize) -> usize {
    (current as isize + step).rem_euclid(len as isize) as usize
}

impl Workbench {
    pub(crate) fn has_modal(&self) -> bool {
        self.modal.is_some()
    }

    fn active_index(&self) -> Option<usize> {
        self.tabs.iter().position(|t| Some(t.id) == self.active)
    }

    /// Shows tab `index`. The keyboard stays in the workbench: the input that had it may be gone.
    fn show_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else { return };
        window.focus(&self.focus, cx);
        self.activate_tab(tab.id, cx);
    }

    pub(crate) fn cycle_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(current) = self.active_index() {
            self.show_tab(cycled(current, step, self.tabs.len()), window, cx);
        }
    }

    /// `usize::MAX` = the last one.
    pub(crate) fn go_to_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let index = if index == usize::MAX { self.tabs.len().saturating_sub(1) } else { index };
        self.show_tab(index, window, cx);
    }

    pub(crate) fn focus_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.active_tab().map(|t| t.url.clone()) else { return };
        url.update(cx, |url, cx| {
            url.focus(window, cx);
            url.select_all(window, cx);
        });
    }

    pub(crate) fn show_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        if let Some(tab) = self.tab_mut(id) {
            tab.section = section;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Always a new tab, even when the request is already open.
    pub(crate) fn open_request_in_new_tab(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        match ws.read_request(path) {
            Ok(doc) => {
                let tab = self.build_tab(Some(path.clone()), doc, window, cx);
                tab.url.update(cx, |url, cx| url.focus(window, cx));
                self.push_tab(tab, self.tabs.len(), cx);
            }
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
    }

    pub(super) fn push_tab(&mut self, tab: RequestTab, index: usize, cx: &mut Context<Self>) {
        self.active = Some(tab.id);
        self.tabs.insert(index.min(self.tabs.len()), tab);
        self.state_changed(cx);
    }

    /// Remembers a tab that is about to close (an untouched empty draft is not worth it).
    pub(super) fn remember_closed(&mut self, index: usize, cx: &App) {
        let tab = &self.tabs[index];
        let doc = tab.to_doc(cx);
        if tab.path.is_none() && doc == empty_like(&doc) {
            return;
        }
        self.closed.push(ClosedTab { path: tab.path.clone(), doc, hook_start: tab.hook_pane.read(cx).start().clone(), index, section: tab.section, dirty: tab.dirty });
    }

    pub(crate) fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(closed) = self.closed.pop() else { return ui_toast::show(Toast::info("No closed tab to reopen"), cx) };
        let on_disk = closed.path.as_ref().and_then(|p| self.workspace.as_ref().and_then(|ws| ws.read_request(p).ok()));
        let open = closed.path.as_ref().is_some_and(|p| self.tabs.iter().any(|t| t.path.as_ref() == Some(p)));
        if let (Some(path), false, false, true) = (&closed.path, closed.dirty, open, on_disk.is_none()) {
            return ui_toast::show(Toast::info(format!("{path} no longer exists")), cx);
        }
        if let (Some(path), false) = (&closed.path, closed.dirty)
            && open
        {
            return self.open_request(path, true, window, cx);
        }
        // Unsaved edits come back; a file that is gone or already open makes it a draft.
        let path = closed.path.filter(|_| on_disk.is_some() && !open);
        let doc = match (&on_disk, closed.dirty) {
            (Some(saved), false) => saved.clone(),
            _ => closed.doc,
        };
        let saved = if path.is_some() { on_disk.unwrap_or_default() } else { empty_like(&doc) };
        let mut tab = self.build_tab(path, doc, window, cx);
        if closed.dirty {
            tab.hook_pane.update(cx, |pane, cx| pane.go_on_from(closed.hook_start, cx));
        }
        tab.saved = saved;
        tab.dirty = tab.to_doc(cx) != tab.saved;
        tab.section = closed.section;
        tab.response = ResponseState::Empty;
        tab.url.update(cx, |url, cx| url.focus(window, cx));
        self.push_tab(tab, closed.index, cx);
    }

    /// Writes every changed tab that has a file. Drafts need a name and files changed on disk need
    /// a decision, so both are only counted.
    pub(crate) fn save_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending: Vec<(u64, Option<ItemPath>, bool)> = self.tabs.iter().filter(|t| t.dirty).map(|t| (t.id, t.path.clone(), t.changed_on_disk)).collect();
        if pending.is_empty() {
            return ui_toast::show(Toast::info("Nothing to save"), cx);
        }
        let (mut saved, mut drafts, mut conflicts) = (0, 0, 0);
        for (id, path, changed_on_disk) in pending {
            let Some(path) = path else {
                drafts += 1;
                continue;
            };
            if changed_on_disk {
                conflicts += 1;
                continue;
            }
            self.absorb_typed_query(id, window, cx);
            match self.write_tab(id, &path, cx) {
                Ok(()) => saved += 1,
                Err(err) => ui_toast::show(Toast::error(format!("Couldn't save {path}: {err:#}")), cx),
            }
        }
        let mut parts = vec![format!("Saved {saved} request(s)")];
        if drafts > 0 {
            parts.push(format!("{drafts} draft(s) need a name"));
        }
        if conflicts > 0 {
            parts.push(format!("{conflicts} changed on disk, save them one by one"));
        }
        ui_toast::show(Toast::info(parts.join(" · ")), cx);
        self.state_changed(cx);
    }

    pub(crate) fn copy_active_as_curl(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.active {
            self.copy_as_curl(id, cx);
        }
    }

    pub(crate) fn open_new_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_name_prompt(NamePurpose::NewFolder { parent: None }, "", window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::cycled;

    #[test]
    fn tab_cycling_wraps_both_ways() {
        assert_eq!([cycled(2, 1, 3), cycled(0, -1, 3), cycled(1, 1, 3), cycled(0, 1, 1)], [0, 2, 2, 0]);
    }
}
