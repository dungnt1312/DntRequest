//! Keyboard use of the tree: arrows move, fold and unfold, Enter opens, the registry's rename /
//! duplicate / delete keys act on the cursor, Esc cancels the rename, clears the filter or leaves
//! the search view. The list keys are off while a text input has the keyboard.

use super::tree_filter::Row;
use super::{SideView, TreeEvent, TreePanel};
use crate::app_commands::actions::{DeleteItem, DuplicateItem, RenameItem};
use crate::app_commands::{CancelTree, FilterDown, Fold, OpenItem, SelectDown, SelectUp, TREE_CONTEXT, Unfold};
use gpui_kit::*;
use req_core::item_path::ItemPath;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum NavKey {
    Up,
    Down,
    Left,
    Right,
}

#[derive(PartialEq, Debug)]
pub(crate) enum Nav {
    Select(usize),
    /// Fold or unfold the folder at this row.
    Toggle(usize),
    Stay,
}

pub(crate) fn navigate(rows: &[Row], current: Option<usize>, key: NavKey) -> Nav {
    let Some(last) = rows.len().checked_sub(1) else { return Nav::Stay };
    let Some(at) = current else { return Nav::Select(if key == NavKey::Up { last } else { 0 }) };
    let row = &rows[at];
    match key {
        NavKey::Up => Nav::Select(at.saturating_sub(1)),
        NavKey::Down => Nav::Select((at + 1).min(last)),
        NavKey::Left if row.is_folder && row.expanded => Nav::Toggle(at),
        NavKey::Left => rows[..at].iter().rposition(|r| r.depth < row.depth).map_or(Nav::Stay, Nav::Select),
        NavKey::Right if row.is_folder && !row.expanded => Nav::Toggle(at),
        NavKey::Right if rows.get(at + 1).is_some_and(|next| next.depth > row.depth) => Nav::Select(at + 1),
        NavKey::Right => Nav::Stay,
    }
}

impl TreePanel {
    fn cursor(&self, rows: &[Row]) -> Option<usize> {
        let (path, is_folder) = self.selected.as_ref()?;
        rows.iter().position(|r| r.path == *path && r.is_folder == *is_folder)
    }

    fn press(&mut self, key: NavKey, cx: &mut Context<Self>) {
        if self.view != SideView::Collections {
            return;
        }
        let rows = self.rows(cx);
        match navigate(&rows, self.cursor(&rows), key) {
            Nav::Select(index) => {
                self.selected = Some((rows[index].path.clone(), rows[index].is_folder));
                self.scroll_to_row(&rows, index);
                cx.notify();
            }
            // Folding is off while filtering.
            Nav::Toggle(index) if self.filter.read(cx).value().trim().is_empty() => self.toggle_folder(&rows[index].path.clone(), cx),
            Nav::Toggle(_) | Nav::Stay => {}
        }
    }

    /// The selected item, only while it is on screen (a key must not act on a hidden one).
    pub(super) fn visible_selection(&self, cx: &App) -> Option<(ItemPath, bool)> {
        if self.view != SideView::Collections {
            return None;
        }
        let rows = self.rows(cx);
        self.cursor(&rows).map(|i| (rows[i].path.clone(), rows[i].is_folder))
    }

    pub(super) fn open_selected(&mut self, cx: &mut Context<Self>) {
        match self.visible_selection(cx) {
            Some((path, true)) => self.toggle_folder(&path, cx),
            Some((path, false)) => cx.emit(TreeEvent::OpenRequest(path)),
            None => {}
        }
    }

    /// While filtering, the cursor is on the first matching request: Enter opens it.
    pub(super) fn filter_changed(&mut self, cx: &mut Context<Self>) {
        let filtering = !self.filter.read(cx).value().trim().is_empty();
        if filtering || self.visible_selection(cx).is_none() {
            self.select_first_match(cx);
        }
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view == SideView::Search {
            if !self.search.update(cx, |search, cx| search.clear(window, cx)) {
                self.view = SideView::Collections;
                window.focus(&self.focus, cx);
                cx.notify();
            }
        } else if self.rename.is_some() {
            self.cancel_rename(window, cx);
        } else if !self.filter.read(cx).value().is_empty() {
            self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            // Nothing of the tree to close: the root handles Esc.
            cx.propagate();
        }
    }

    pub(super) fn on_tree_actions(&self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        panel
            .key_context(TREE_CONTEXT)
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.press(NavKey::Up, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.press(NavKey::Down, cx)))
            .on_action(cx.listener(|this, _: &Fold, _, cx| this.press(NavKey::Left, cx)))
            .on_action(cx.listener(|this, _: &Unfold, _, cx| this.press(NavKey::Right, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, _, cx| this.open_selected(cx)))
            .on_action(cx.listener(|this, _: &RenameItem, window, cx| this.rename_selected(window, cx)))
            .on_action(cx.listener(|this, _: &DuplicateItem, _, cx| this.duplicate_selected(cx)))
            .on_action(cx.listener(|this, _: &DeleteItem, _, cx| this.delete_selected(cx)))
            .on_action(cx.listener(|this, _: &FilterDown, window, cx| this.filter_down(window, cx)))
            .on_action(cx.listener(|this, _: &CancelTree, window, cx| this.cancel(window, cx)))
    }

    /// Asks the workbench to delete; the cursor moves to the next item that stays.
    pub(super) fn request_delete(&mut self, path: ItemPath, is_folder: bool, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if let Some(at) = rows.iter().position(|r| r.path == path && r.is_folder == is_folder) {
            let depth = rows[at].depth;
            let next = rows[at + 1..].iter().find(|r| r.depth <= depth).or_else(|| rows[..at].last());
            self.selected = next.map(|r| (r.path.clone(), r.is_folder));
        }
        cx.emit(TreeEvent::Delete { path, is_folder });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tree_filter::Row;
    use super::{Nav, NavKey, navigate};
    use req_core::item_path::ItemPath;

    fn row(depth: usize, path: &str, is_folder: bool, expanded: bool) -> Row {
        Row { depth, path: ItemPath::parse(path).unwrap(), is_folder, method: String::new(), expanded }
    }

    #[test]
    fn arrows_move_fold_and_go_to_parent() {
        let rows = [row(0, "a", true, true), row(1, "a/x", false, false), row(1, "a/b", true, false), row(0, "c", false, false)];
        assert_eq!(navigate(&rows, None, NavKey::Down), Nav::Select(0));
        assert_eq!(navigate(&rows, None, NavKey::Up), Nav::Select(3));
        assert_eq!(navigate(&rows, Some(3), NavKey::Down), Nav::Select(3));
        assert_eq!(navigate(&rows, Some(0), NavKey::Up), Nav::Select(0));
        assert_eq!(navigate(&rows, Some(0), NavKey::Left), Nav::Toggle(0));
        assert_eq!(navigate(&rows, Some(0), NavKey::Right), Nav::Select(1));
        assert_eq!(navigate(&rows, Some(1), NavKey::Left), Nav::Select(0));
        assert_eq!(navigate(&rows, Some(2), NavKey::Left), Nav::Select(0));
        assert_eq!(navigate(&rows, Some(2), NavKey::Right), Nav::Toggle(2));
        assert_eq!(navigate(&rows, Some(3), NavKey::Left), Nav::Stay);
        assert_eq!(navigate(&[], None, NavKey::Down), Nav::Stay);
    }
}
