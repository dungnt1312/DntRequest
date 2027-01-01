//! The context menu of the tree: on a row (right-click or its "…" button) and on the empty space.

use super::tree_filter::request_file;
use crate::app_commands::{CommandId, shortcut};
use super::{TreeEvent, TreePanel};
use crate::ui::ui_context_menu::{ContextMenu, MenuItem};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::item_path::ItemPath;

impl TreePanel {
    pub(super) fn item(label: &'static str, cx: &mut Context<Self>, run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> MenuItem {
        let this = cx.entity().downgrade();
        MenuItem::new(label, move |window, cx| {
            this.update(cx, |this, cx| run(this, window, cx)).ok();
        })
    }

    pub(super) fn open_menu(&mut self, position: Point<Pixels>, items: Vec<MenuItem>, window: &mut Window, cx: &mut Context<Self>) {
        let menu = cx.new(|cx| ContextMenu::new(position, items, window, cx));
        let sub = cx.subscribe(&menu, |this, menu, _: &DismissEvent, cx| {
            // A newer menu may already have replaced this one.
            if this.menu.as_ref().is_some_and(|(open, _)| *open == menu) {
                this.menu = None;
                cx.notify();
            }
        });
        self.menu = Some((menu, sub));
        cx.notify();
    }

    pub(super) fn open_item_menu(&mut self, path: ItemPath, is_folder: bool, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selected = Some((path.clone(), is_folder));
        // New items go into the folder, or next to the request.
        let parent = if is_folder { Some(path.clone()) } else { path.parent() };
        let (p1, p2, p3) = (parent.clone(), parent.clone(), parent);
        let (settings, run, checked, colored, duplicate) = (path.clone(), path.clone(), path.clone(), path.clone(), path.clone());
        let (rename, reveal, copy, export) = (path.clone(), path.clone(), path.clone(), path.clone());
        let is_collection = is_folder && path.parent().is_none();
        // A WebSocket never runs by itself.
        let can_be_checked = is_folder || (path.parent().is_some() && !self.workspace.as_ref().is_some_and(|ws| ws.is_websocket(&path)));
        let mut check = can_be_checked.then(|| Self::item("Schedule check…", cx, move |_, _, cx| cx.emit(TreeEvent::ScheduleCheck { path: checked.clone(), is_folder })));
        let mut items = Vec::new();
        if is_folder {
            items.push(Self::item("Settings", cx, move |_, _, cx| cx.emit(TreeEvent::Settings(settings.clone(), None))));
            items.push(Self::item(if is_collection { "Run collection" } else { "Run folder" }, cx, move |_, _, cx| cx.emit(TreeEvent::RunFolder(run.clone()))).hint(shortcut(CommandId::RunFolder).unwrap_or_default()));
            items.extend(check.take());
            items.push(MenuItem::Separator);
        }
        items.extend([
            Self::item("New request", cx, move |_, _, cx| cx.emit(TreeEvent::NewRequest { parent: p1.clone() })),
            Self::item("New WebSocket", cx, move |_, _, cx| cx.emit(TreeEvent::NewWebSocket { parent: p3.clone() })),
            Self::item("New folder", cx, move |_, _, cx| cx.emit(TreeEvent::NewFolder { parent: p2.clone() })),
            MenuItem::Separator,
            Self::item("Rename", cx, move |this, window, cx| this.start_rename(rename.clone(), is_folder, window, cx)).hint(shortcut(CommandId::RenameItem).unwrap_or_default()),
        ]);
        if is_folder {
            items.push(Self::item("Color…", cx, move |this, window, cx| this.open_color_menu(colored.clone(), position, window, cx)));
        } else {
            items.push(Self::item("Duplicate", cx, move |_, _, cx| cx.emit(TreeEvent::Duplicate(duplicate.clone()))).hint(shortcut(CommandId::DuplicateItem).unwrap_or_default()));
            items.extend(check.take());
        }
        items.extend([
            MenuItem::Separator,
            Self::item("Reveal in Explorer", cx, move |this, _, cx| this.reveal(&reveal, is_folder, cx)),
            Self::item("Copy path", cx, move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy.as_str().to_string()));
                ui_toast::show(Toast::success("Path copied"), cx);
            }),
        ]);
        if is_collection {
            items.push(Self::item("Export as Postman…", cx, move |_, _, cx| cx.emit(TreeEvent::Export(export.as_str().to_string()))));
        }
        items.extend([MenuItem::Separator, Self::item("Delete", cx, move |this, _, cx| this.request_delete(path.clone(), is_folder, cx)).hint(shortcut(CommandId::DeleteItem).unwrap_or_default()).danger()]);
        self.open_menu(position, items, window, cx);
    }

    pub(super) fn open_root_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let items = vec![
            Self::item("New request", cx, |_, _, cx| cx.emit(TreeEvent::NewRequest { parent: None })),
            Self::item("New collection", cx, |_, _, cx| cx.emit(TreeEvent::NewFolder { parent: None })),
            Self::item("Import file or cURL", cx, |_, _, cx| cx.emit(TreeEvent::Import)),
        ];
        self.open_menu(position, items, window, cx);
    }

    fn reveal(&mut self, path: &ItemPath, is_folder: bool, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        let file = if is_folder { path.parts().fold(ws.root().to_path_buf(), |dir, part| dir.join(part)) } else { request_file(ws, path) };
        if file.exists() {
            cx.reveal_path(&file);
        } else {
            ui_toast::show(Toast::error(format!("{path} is no longer on disk")), cx);
        }
    }
}
