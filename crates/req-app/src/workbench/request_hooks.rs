//! The hooks of request tabs, and the ways to them: from a blocked send, from Approvals and from the folder one is
//! inherited from.

use super::hook_pane::{HookPane, HookPaneEvent};
use super::request_tab::Section;
use super::settings_part::SettingsPart;
use super::workbench_events::WorkbenchEvent;
use super::Workbench;
use gpui_kit::*;
use req_core::hook_editor_state::HookTexts;
use req_core::item_path::ItemPath;

impl Workbench {
    pub(super) fn hook_pane(&self, id: u64, path: Option<ItemPath>, texts: HookTexts, window: &mut Window, cx: &mut Context<Self>) -> (Entity<HookPane>, Subscription) {
        let ws = self.workspace.clone();
        let pane = cx.new(|cx| HookPane::new(ws, true, path, texts, window, cx));
        let sub = Self::follow_hook_pane(&pane, Some(id), window, cx);
        (pane, sub)
    }

    /// `tab`: the request tab it is a part of.
    pub(super) fn follow_hook_pane(pane: &Entity<HookPane>, tab: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe_in(pane, window, move |this, _, event: &HookPaneEvent, window, cx| match (event, tab) {
            (HookPaneEvent::Edited, Some(id)) => this.on_tab_edited(id, window, cx),
            (HookPaneEvent::Edited, None) => cx.notify(),
            (HookPaneEvent::OpenFolder(folder), _) => cx.emit(WorkbenchEvent::OpenSettings(folder.clone(), Some(SettingsPart::Hooks))),
        })
    }

    pub(super) fn refresh_hooks(&self, id: u64, cx: &mut App) {
        if let Some(tab) = self.tab(id) {
            let path = tab.path.clone();
            tab.hook_pane.update(cx, |pane, cx| pane.refresh(path, cx));
        }
    }

    /// Before a send: files can be edited outside the app without a sign of it. The user would send the hook they see,
    /// while everybody else sends the one in the file.
    pub(super) fn take_hooks_of_file(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, ws)) = self.tab(id).zip(self.workspace.as_ref()) else { return };
        let Some(doc) = tab.path.as_ref().and_then(|path| ws.read_request(path).ok()) else { return };
        if !HookTexts::of(&doc).is_same_everywhere(&HookTexts::of(&tab.saved)) {
            let dirty = tab.dirty;
            if let Some(tab) = self.tab_mut(id) {
                if dirty {
                    tab.changed_on_disk = true;
                } else {
                    tab.saved = doc.clone();
                }
            }
            if !dirty {
                self.replace_tab_doc(id, doc, window, cx);
            }
        }
        self.refresh_hooks(id, cx);
    }

    /// The Hooks section with the first one that waits open. It approves nothing.
    pub(super) fn show_waiting_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_section(Section::Hooks, window, cx);
        if let Some(tab) = self.active_tab() {
            tab.hook_pane.update(cx, |pane, cx| pane.open_first(cx));
        }
    }

    /// "Review" in Approvals for a hook of a request.
    pub(crate) fn review_request_hooks(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        self.open_request(path, false, window, cx);
        if let Some(id) = self.active_tab().filter(|tab| tab.path.as_ref() == Some(path)).map(|tab| tab.id) {
            self.refresh_hooks(id, cx);
            self.show_waiting_hooks(window, cx);
        }
    }
}
