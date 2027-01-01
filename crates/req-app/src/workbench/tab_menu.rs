//! The right-click menu of a request tab: closing several, moving it to another panel, and what concerns its file.

use super::{TabMove, Workbench, WorkbenchEvent};
use crate::app_commands::{CommandId, shortcut};
use crate::ui::ui_context_menu::{MenuItem, open_menu};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::SplitAxis;

/// Another panel, as a place for the tab.
pub(crate) struct OtherPanel {
    pub id: EditorPanelId,
    /// "2 (shop · staging)".
    pub label: String,
    pub same_project: bool,
}

#[derive(Clone, Copy)]
enum CloseSet {
    Others,
    Right,
    All,
}

impl Workbench {
    /// Closes the clean tabs of the set; those with unsaved edits stay.
    fn close_tabs(&mut self, anchor: u64, set: CloseSet, cx: &mut Context<Self>) {
        let Some(at) = self.tabs.iter().position(|t| t.id == anchor) else { return };
        let chosen: Vec<(u64, bool)> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| match set {
                CloseSet::Others => t.id != anchor,
                CloseSet::Right => *i > at,
                CloseSet::All => true,
            })
            .map(|(_, t)| (t.id, t.dirty))
            .collect();
        let kept = chosen.iter().filter(|(_, dirty)| *dirty).count();
        for (id, dirty) in chosen {
            if !dirty {
                self.close_tab(id, cx);
            }
        }
        if kept > 0 {
            ui_toast::show(Toast::info(format!("{kept} tab(s) with unsaved edits kept open")), cx);
        }
    }

    fn reveal_in_tree(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(path) = self.tab(id).and_then(|t| t.path.clone()) else { return };
        cx.emit(WorkbenchEvent::ShowSidebar);
        self.tree_panel.update(cx, |tree, cx| tree.reveal_request(path, cx));
    }

    /// "Split right" and "Split down" here take the tab along, unlike the buttons and keys of that name, so no key is shown.
    fn move_items(&self, id: u64, others: Vec<OtherPanel>, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let this = cx.entity().downgrade();
        let item = |label: String, to: TabMove| {
            let this = this.clone();
            MenuItem::new(label, move |_, cx| {
                this.update(cx, |_, cx| cx.emit(WorkbenchEvent::MoveTab { tab: id, to })).ok();
            })
        };
        let mut items = vec![item("Split right".into(), TabMove::Split(SplitAxis::Row)), item("Split down".into(), TabMove::Split(SplitAxis::Column))];
        items.extend(others.into_iter().map(|panel| {
            let item = item(format!("Move to panel {}", panel.label), TabMove::Panel(panel.id));
            if panel.same_project { item } else { item.disabled(true).hint("other project") }
        }));
        items
    }

    /// `others`: the other panels of the window, from `AppRoot`, which answers `WorkbenchEvent::OpenTabMenu` with this.
    pub(crate) fn open_tab_menu(&mut self, id: u64, position: Point<Pixels>, others: Vec<OtherPanel>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let path = self.tabs[index].path.clone();
        let this = cx.entity().downgrade();
        let item = |label: &'static str, run: fn(&mut Workbench, u64, &mut Context<Workbench>)| {
            let this = this.clone();
            MenuItem::new(label, move |_, cx| {
                this.update(cx, |this, cx| run(this, id, cx)).ok();
            })
        };
        let (copy, save_as) = (path.clone(), this.clone());
        let mut items = vec![
            item("Close", |this, id, cx| this.request_close_tab(id, cx)).hint(shortcut(CommandId::CloseTab).unwrap_or_default()),
            item("Close others", |this, id, cx| this.close_tabs(id, CloseSet::Others, cx)).disabled(self.tabs.len() < 2),
            item("Close to the right", |this, id, cx| this.close_tabs(id, CloseSet::Right, cx)).disabled(index + 1 == self.tabs.len()),
            item("Close all", |this, id, cx| this.close_tabs(id, CloseSet::All, cx)),
            MenuItem::Separator,
        ];
        items.extend(self.move_items(id, others, cx));
        items.extend([
            MenuItem::Separator,
            MenuItem::new("Save as…", move |window, cx| {
                save_as.update(cx, |this, cx| this.save_tab_as(id, window, cx)).ok();
            })
            .hint(shortcut(CommandId::SaveRequestAs).unwrap_or_default()),
            item("Reveal in tree", |this, id, cx| this.reveal_in_tree(id, cx)).disabled(path.is_none()),
            MenuItem::new("Copy path", move |_, cx| {
                if let Some(path) = &copy {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.as_str().to_string()));
                }
            })
            .disabled(path.is_none()),
        ]);
        open_menu(|this: &mut Self| &mut this.tab_menu, self, position, items, window, cx);
    }
}
