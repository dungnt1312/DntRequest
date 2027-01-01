//! Keyboard and row operations of a table: Tab / Shift+Tab / Enter walk the cells (the trailing
//! empty row makes a new one), a pasted block becomes rows, and rows can be duplicated, removed or
//! moved.

use super::super::Workbench;
use super::TableKind;
use gpui_kit::component::input::{IndentInline, InputState, OutdentInline, Paste};
use gpui_kit::*;
use req_core::key_value_text::parse_pasted;

impl Workbench {
    /// The cells of a table in reading order.
    fn cells(&self, tab_id: u64, kind: TableKind) -> Vec<(usize, Entity<InputState>)> {
        let Some(table) = self.tab(tab_id).map(|tab| Self::table(tab, kind)) else { return Vec::new() };
        table
            .rows
            .iter()
            .enumerate()
            .flat_map(|(row, r)| {
                let description = table.show_description.then(|| (row, r.description.clone()));
                // The names of path variables are no fields.
                let name = (kind != TableKind::Path).then(|| (row, r.key.clone()));
                name.into_iter().chain([(row, r.value.clone())]).chain(description)
            })
            .collect()
    }

    pub(super) fn next_cell(&mut self, tab_id: u64, kind: TableKind, from: &Entity<InputState>, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cells = self.cells(tab_id, kind);
        let Some(at) = cells.iter().position(|(_, input)| input == from) else { return };
        let next = if forward { at.checked_add(1) } else { at.checked_sub(1) };
        if let Some((_, input)) = next.and_then(|i| cells.get(i)) {
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.select_all(window, cx);
            });
        }
    }

    fn focused_cell(&self, tab_id: u64, kind: TableKind, window: &Window, cx: &App) -> Option<(usize, Entity<InputState>)> {
        self.cells(tab_id, kind).into_iter().find(|(_, input)| input.focus_handle(cx).is_focused(window))
    }

    fn walk(&mut self, tab_id: u64, kind: TableKind, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = self.focused_cell(tab_id, kind, window, cx) {
            cx.stop_propagation();
            self.next_cell(tab_id, kind, &input, forward, window, cx);
        }
    }

    fn paste_rows(&mut self, tab_id: u64, kind: TableKind, window: &mut Window, cx: &mut Context<Self>) {
        if kind == TableKind::Path {
            return;
        }
        let Some((row, _)) = self.focused_cell(tab_id, kind, window, cx) else { return };
        let Some(pairs) = cx.read_from_clipboard().and_then(|item| item.text()).and_then(|text| parse_pasted(&text)) else { return };
        cx.stop_propagation();
        self.push_undo(tab_id, cx);
        // An untouched row is filled; otherwise the rows go below it.
        let empty = self.tab(tab_id).and_then(|tab| Self::table(tab, kind).rows.get(row)).is_some_and(|r| r.key.read(cx).value().is_empty() && r.value.read(cx).value().is_empty());
        self.insert_rows(tab_id, kind, if empty { row } else { row + 1 }, &pairs, window, cx);
    }

    /// Tab and paste are taken from the cells before the inputs handle them.
    pub(super) fn on_cell_actions(&self, tab_id: u64, kind: TableKind, list: Div, cx: &mut Context<Self>) -> Div {
        list.capture_action(cx.listener(move |this, _: &IndentInline, window, cx| this.walk(tab_id, kind, true, window, cx)))
            .capture_action(cx.listener(move |this, _: &OutdentInline, window, cx| this.walk(tab_id, kind, false, window, cx)))
            .capture_action(cx.listener(move |this, _: &Paste, window, cx| this.paste_rows(tab_id, kind, window, cx)))
    }

    pub(super) fn set_kv_enabled(&mut self, id: u64, kind: TableKind, index: usize, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.push_undo(id, cx);
        if let Some(row) = self.tab_mut(id).and_then(|tab| Self::table_mut(tab, kind).rows.get_mut(index)) {
            row.enabled = enabled;
        }
        self.on_tab_edited(id, window, cx);
    }

    pub(super) fn remove_kv_row(&mut self, id: u64, kind: TableKind, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.push_undo(id, cx);
        if let Some(tab) = self.tab_mut(id) {
            let rows = &mut Self::table_mut(tab, kind).rows;
            if index < rows.len() {
                rows.remove(index);
            }
        }
        self.suggest = None;
        self.on_tab_edited(id, window, cx);
    }

    pub(super) fn duplicate_kv_row(&mut self, id: u64, kind: TableKind, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pair) = self.tab(id).and_then(|tab| {
            let table = Self::table(tab, kind);
            let row = table.rows.get(index)?;
            let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
            Some(req_core::request_model::KeyValue { key: text(&row.key), value: text(&row.value), enabled: row.enabled, description: text(&row.description) })
        }) else {
            return;
        };
        self.push_undo(id, cx);
        self.insert_rows(id, kind, index + 1, &[pair], window, cx);
    }

    /// Drops the dragged row where row `to` is; the trailing empty row stays last.
    pub(super) fn move_kv_row(&mut self, id: u64, kind: TableKind, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.push_undo(id, cx);
        if let Some(tab) = self.tab_mut(id) {
            let rows = &mut Self::table_mut(tab, kind).rows;
            let last = rows.len().saturating_sub(1);
            if from < last && from != to {
                let row = rows.remove(from);
                rows.insert(to.min(last - 1), row);
            }
        }
        self.on_tab_edited(id, window, cx);
    }
}
