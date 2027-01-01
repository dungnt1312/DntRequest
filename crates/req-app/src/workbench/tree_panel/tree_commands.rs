//! What commands ask of the tree from outside: act on the cursor, focus the filter, show search.

use super::{SideView, TreeEvent, TreePanel};
use gpui_kit::*;
use req_core::item_path::ItemPath;

impl TreePanel {
    pub(crate) fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((path, is_folder)) = self.visible_selection(cx) {
            self.start_rename(path, is_folder, window, cx);
        }
    }

    pub(crate) fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        if let Some((path, false)) = self.visible_selection(cx) {
            cx.emit(TreeEvent::Duplicate(path));
        }
    }

    pub(crate) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if let Some((path, is_folder)) = self.visible_selection(cx) {
            self.request_delete(path, is_folder, cx);
        }
    }

    /// The folder under the cursor (or around the request there) while the tree has the keyboard.
    pub(crate) fn focused_folder(&self, window: &Window, cx: &App) -> Option<ItemPath> {
        let (path, is_folder) = self.focus.is_focused(window).then(|| self.visible_selection(cx))??;
        if is_folder { Some(path) } else { path.parent() }
    }

    /// The folder under the cursor, or around the request there, whatever view is shown.
    pub(crate) fn selected_folder(&self) -> Option<ItemPath> {
        let (path, is_folder) = self.selected.clone()?;
        if is_folder { Some(path) } else { path.parent() }
    }

    pub(super) fn select_first_match(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if let Some(index) = rows.iter().position(|r| !r.is_folder) {
            self.selected = Some((rows[index].path.clone(), false));
            self.scroll_to_row(&rows, index);
        }
    }

    /// Down from the filter box: into the list, on the first match.
    pub(super) fn filter_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The inline rename is an input too: it keeps its own Down.
        if !self.filter.focus_handle(cx).is_focused(window) {
            return cx.propagate();
        }
        window.focus(&self.focus, cx);
        self.select_first_match(cx);
        cx.notify();
    }

    pub(crate) fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = SideView::Collections;
        self.filter.update(cx, |filter, cx| {
            filter.focus(window, cx);
            filter.select_all(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn show_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = SideView::Search;
        self.search.update(cx, |search, cx| search.focus(window, cx));
        cx.notify();
    }
}
