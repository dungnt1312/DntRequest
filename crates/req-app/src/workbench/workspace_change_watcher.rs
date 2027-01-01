//! Keeps the workbench in step with files changed behind its back by the AI chat or an MCP
//! client (both write through `req_core`, which bumps `change_counter`): a 500 ms timer reloads
//! the tree, reloads clean tabs from disk and flags dirty ones as "changed on disk".

use super::Workbench;
use gpui_kit::*;
use req_core::workspace_store::change_counter;
use std::time::Duration;

impl Workbench {
    pub(crate) fn watch_workspace_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if this.update_in(cx, |this, window, cx| this.apply_workspace_changes(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn apply_workspace_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = change_counter();
        if now == self.seen_changes {
            return;
        }
        self.seen_changes = now;
        self.sync_settings_tabs(window, cx);
        self.reload_lists(cx);
        let Some(ws) = self.workspace.clone() else { return };
        for index in 0..self.tabs.len() {
            let Some(path) = self.tabs[index].path.clone() else { continue };
            // A running send belongs to this tab's id: look at the file again once it has ended.
            if matches!(self.tabs[index].response, super::request_tab::ResponseState::Sending) {
                self.seen_changes = now.wrapping_sub(1);
                continue;
            }
            match ws.read_request(&path) {
                // Its folder's settings, or an approval, may have changed.
                Ok(doc) if doc == self.tabs[index].saved => {
                    let id = self.tabs[index].id;
                    self.refresh_waiting_captures(id);
                    self.refresh_hooks(id, cx);
                }
                Ok(doc) if !self.tabs[index].dirty => {
                    // Clean tab: show the new content, keeping the tab's place, section and response.
                    let id = self.tabs[index].id;
                    self.tabs[index].saved = doc.clone();
                    self.replace_tab_doc(id, doc, window, cx);
                    self.refresh_waiting_captures(id);
                    self.refresh_hooks(id, cx);
                }
                Ok(_) => {
                    self.tabs[index].changed_on_disk = true;
                    self.refresh_hooks(self.tabs[index].id, cx);
                }
                // Deleted or renamed: the tab becomes an unsaved draft so nothing typed is lost.
                Err(_) if !ws.exists(&path) => {
                    self.tabs[index].path = None;
                    self.tabs[index].dirty = true;
                    self.refresh_hooks(self.tabs[index].id, cx);
                }
                Err(_) => {}
            }
        }
        cx.emit(super::WorkbenchEvent::StateChanged);
        cx.notify();
    }
}
