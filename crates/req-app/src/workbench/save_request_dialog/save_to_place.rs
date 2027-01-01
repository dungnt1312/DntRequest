//! The workbench's side of the save dialog: opening it for a tab and writing the tab to the chosen place. A first
//! save goes the way of every save of the user (`write_tab`). "Save as" writes a copy, which confirms nothing.

use super::super::Workbench;
use super::super::modals::Modal;
use super::super::request_tab::{ResponseState, SendCancel};
use super::{OpenSaveDialog, SaveDialogEvent, SaveKind, SaveRequestDialog};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::hook_editor_state::HookTexts;
use req_core::item_path::ItemPath;
use req_core::save_destination::{save_copy, suggested_name};

impl Workbench {
    pub(crate) fn save_active_tab_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active {
            self.save_tab_as(id, window, cx);
        }
    }

    /// A request without a file has nothing to copy: this is its first save.
    pub(crate) fn save_tab_as(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.absorb_typed_query(id, window, cx);
        let Some(tab) = self.tab(id) else { return };
        let kind = if tab.path.is_some() { SaveKind::Copy } else { SaveKind::New };
        self.open_save_dialog(id, kind, window, cx);
    }

    pub(crate) fn open_save_dialog(&mut self, id: u64, kind: SaveKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return ui_toast::show(Toast::error("The workspace folder isn't open"), cx) };
        let Some(tab) = self.tab(id) else { return };
        let name = tab.path.as_ref().map_or_else(|| suggested_name(&tab.to_doc(cx)), |path| path.name().to_string());
        let wanted = [self.tree_panel.read(cx).selected_folder(), self.last_save_folder.as_deref().and_then(|path| ItemPath::parse(path).ok())];
        let colors = self.tree_panel.read(cx).folder_colors().clone();
        let back = window.focused(cx);
        let dialog = cx.new(|cx| SaveRequestDialog::new(ws, kind, name, wanted, colors, window, cx));
        let sub = cx.subscribe_in(&dialog, window, move |this, dialog, event: &SaveDialogEvent, window, cx| match event {
            SaveDialogEvent::Cancel => this.close_save_dialog(window, cx),
            SaveDialogEvent::Save(path) => match this.save_tab_at(id, kind, path, cx) {
                Ok(()) => this.close_save_dialog(window, cx),
                Err(error) => dialog.update(cx, |dialog, cx| dialog.show_error(error, cx)),
            },
        });
        self.modal = Some(Modal::SaveTo(OpenSaveDialog { dialog, back, _sub: sub }));
        cx.notify();
    }

    fn close_save_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Modal::SaveTo(open)) = self.modal.take() {
            window.focus(open.back.as_ref().unwrap_or(&self.focus), cx);
        }
        cx.notify();
    }

    /// `Err` = nothing was written.
    fn save_tab_at(&mut self, id: u64, kind: SaveKind, path: &ItemPath, cx: &mut Context<Self>) -> Result<(), SharedString> {
        let result = match kind {
            SaveKind::New => self.write_tab(id, path, cx),
            SaveKind::Copy => self.write_copy(id, path, cx),
        };
        let written = self.tab(id).is_some_and(|tab| tab.path.as_ref() == Some(path));
        match result {
            Ok(()) if self.tab(id).is_some_and(|tab| tab.saved.captures.iter().any(|capture| tab.holds_back(capture))) => {
                ui_toast::show(Toast::info(format!("Saved {path}. Its captures wait for your confirmation there.")), cx);
            }
            Ok(()) if self.tab(id).is_some_and(|tab| tab.hook_pane.read(cx).needs_a_look()) => ui_toast::show(Toast::info(format!("Saved {path}. Its hooks wait for your review there.")), cx),
            Ok(()) => ui_toast::show(Toast::success(format!("Saved {path}")), cx),
            // Written, but something about it was not: the dialog has done its work.
            Err(err) if written => ui_toast::show(Toast::error(format!("{err:#}")), cx),
            Err(err) => return Err(format!("{err:#}").into()),
        }
        self.drop_response_of_other_collection(id, path, cx);
        self.last_save_folder = path.parent().map(|folder| folder.as_str().to_string());
        self.tree_panel.update(cx, |tree, cx| tree.select(path.clone(), false, cx));
        self.state_changed(cx);
        Ok(())
    }

    /// The tab goes on as the copy; the original stays as it is on disk.
    fn write_copy(&mut self, id: u64, path: &ItemPath, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let doc = self.tab(id).ok_or_else(|| anyhow::anyhow!("the tab is closed"))?.to_doc(cx);
        let ws = self.workspace.clone().ok_or_else(|| anyhow::anyhow!("the workspace folder isn't open"))?;
        save_copy(&ws, path, &doc)?;
        if let Some(tab) = self.tab_mut(id) {
            // Undo may bring back a capture of the original: it has no yes here either.
            let original = std::mem::take(&mut tab.saved.captures);
            tab.waiting.extend(original);
            let (pane, hooks) = (tab.hook_pane.clone(), HookTexts::of(&doc));
            tab.now_saved_at(path, doc);
            pane.update(cx, |pane, cx| pane.saved_at(path, hooks, cx));
        }
        self.refresh_waiting_captures(id);
        self.reload_lists(cx);
        self.schedule_draft_save(cx);
        Ok(())
    }

    /// The answer of a send with the secrets of another collection may hold one. From here on it would only be
    /// masked with those of the new collection, for instance in a saved example.
    fn drop_response_of_other_collection(&mut self, id: u64, path: &ItemPath, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_mut(id).filter(|tab| tab.sent_from.as_deref().is_some_and(|sent| sent != path.collection())) else { return };
        tab.sent_from = None;
        tab.sent_environment = None;
        tab.send_generation += 1;
        tab.send_cancel = SendCancel::default();
        tab.response = ResponseState::Empty;
        tab.unresolved.clear();
        tab.response_panel.update(cx, |panel, cx| panel.clear(cx));
    }
}
