//! The key / value tables of a request tab (params, headers, form fields): tick box, name, value,
//! an optional description and row actions. The table always ends with one empty row, so adding a
//! row is just typing in it. In bulk-edit mode the rows are one text.

mod bulk_edit;
mod cell_keys;
mod path_variables_table;
mod row_view;

use super::Workbench;
use super::variables::{SuggestRole, SuggestTarget};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use req_core::key_value_text::{keep_descriptions, parse_bulk};
use req_core::request_model::KeyValue;

/// Which table of the tab a row belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TableKind {
    Params,
    /// One row per `:name` of the URL; its rows are not the user's to add or remove.
    Path,
    Headers,
    Form,
}

pub(crate) struct KvRow {
    pub key: Entity<InputState>,
    pub value: Entity<InputState>,
    pub description: Entity<InputState>,
    pub enabled: bool,
    _subs: [Subscription; 3],
}

#[derive(Default)]
pub(crate) struct KvTable {
    pub rows: Vec<KvRow>,
    /// Set while the table is edited as text.
    bulk: Option<(Entity<TextareaState>, Subscription)>,
    pub show_description: bool,
}

impl KvTable {
    fn row_pairs(&self, cx: &App) -> Vec<KeyValue> {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        self.rows
            .iter()
            .map(|r| KeyValue { key: text(&r.key), value: text(&r.value), enabled: r.enabled, description: text(&r.description) })
            .filter(|kv| !kv.key.is_empty() || !kv.value.is_empty() || !kv.description.is_empty())
            .collect()
    }

    /// Rows with something in them (the trailing empty row is not part of the request).
    pub fn to_pairs(&self, cx: &App) -> Vec<KeyValue> {
        let Some((text, _)) = &self.bulk else { return self.row_pairs(cx) };
        let mut pairs = parse_bulk(&text.read(cx).value());
        keep_descriptions(&self.row_pairs(cx), &mut pairs);
        pairs
    }

    pub fn is_bulk(&self) -> bool {
        self.bulk.is_some()
    }

    fn last_is_empty(&self, cx: &App) -> bool {
        self.rows.last().is_some_and(|r| [&r.key, &r.value, &r.description].iter().all(|i| i.read(cx).value().is_empty()))
    }
}

impl Workbench {
    /// A row whose edits mark tab `tab_id` as changed.
    pub(crate) fn kv_row(tab_id: u64, kind: TableKind, kv: &KeyValue, window: &mut Window, cx: &mut Context<Self>) -> KvRow {
        let make = |text: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_string();
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(text, window, cx);
                state
            })
        };
        let key = make(&kv.key, "Name", window, cx);
        let value = make(&kv.value, if kind == TableKind::Path { "Value needed" } else { "Value" }, window, cx);
        let description = make(&kv.description, "Description", window, cx);
        let (key_role, value_role) = match kind {
            TableKind::Headers => (SuggestRole::HeaderName, SuggestRole::HeaderValue(key.clone())),
            _ => (SuggestRole::Variables, SuggestRole::Variables),
        };
        let mut watch = |input: &Entity<InputState>, role: SuggestRole| {
            cx.subscribe_in(input, window, move |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.on_tab_edited(tab_id, window, cx);
                    this.suggest_for(SuggestTarget::Input(input.clone()), &role, window, cx);
                }
                InputEvent::PressEnter { secondary: false, .. } => this.next_cell(tab_id, kind, input, true, window, cx),
                InputEvent::PressEnter { .. } => this.send_tab(tab_id, window, cx),
                InputEvent::Blur => this.close_suggestions(cx),
                InputEvent::Focus => {}
            })
        };
        let subs = [watch(&key, key_role), watch(&value, value_role), watch(&description, SuggestRole::Variables)];
        KvRow { key, value, description, enabled: kv.enabled, _subs: subs }
    }

    pub(crate) fn kv_table(tab_id: u64, kind: TableKind, pairs: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) -> KvTable {
        let mut table = KvTable {
            rows: pairs.iter().map(|kv| Self::kv_row(tab_id, kind, kv, window, cx)).collect(),
            bulk: None,
            show_description: pairs.iter().any(|kv| !kv.description.is_empty()),
        };
        Self::ensure_trailing_row(tab_id, kind, &mut table, window, cx);
        table
    }

    pub(crate) fn ensure_trailing_row(tab_id: u64, kind: TableKind, table: &mut KvTable, window: &mut Window, cx: &mut Context<Self>) {
        if !table.last_is_empty(cx) {
            table.rows.push(Self::kv_row(tab_id, kind, &KeyValue::default(), window, cx));
        }
    }

    /// Inserts rows before `at` (paste, duplicate, a query moved out of the URL box).
    pub(crate) fn insert_rows(&mut self, tab_id: u64, kind: TableKind, at: usize, pairs: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<KvRow> = pairs.iter().map(|kv| Self::kv_row(tab_id, kind, kv, window, cx)).collect();
        if let Some(tab) = self.tab_mut(tab_id) {
            let table = Self::table_mut(tab, kind);
            let at = at.min(table.rows.len());
            table.show_description |= pairs.iter().any(|kv| !kv.description.is_empty());
            table.rows.splice(at..at, rows);
        }
        self.on_tab_edited(tab_id, window, cx);
    }
}
