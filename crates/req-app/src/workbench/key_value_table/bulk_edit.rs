//! Switching a table between rows and text.

use super::super::Workbench;
use super::TableKind;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;
use req_core::key_value_text::format_bulk;
use req_core::request_model::KeyValue;

impl Workbench {
    pub(crate) fn append_bulk(&mut self, tab_id: u64, kind: TableKind, pairs: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, _)) = self.tab(tab_id).and_then(|tab| Self::table(tab, kind).bulk.as_ref()) else { return };
        let text = text.clone();
        let old = text.read(cx).value().trim_end().to_string();
        let joined = [old, format_bulk(pairs)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
        text.update(cx, |state, cx| state.replace_all(joined, window, cx));
        self.on_tab_edited(tab_id, window, cx);
    }

    pub(super) fn toggle_bulk(&mut self, tab_id: u64, kind: TableKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.tab(tab_id).map(|tab| Self::table(tab, kind)) else { return };
        let (bulk, pairs) = (table.is_bulk(), table.to_pairs(cx));
        self.push_undo(tab_id, cx);
        if bulk {
            let described = self.tab(tab_id).map(|tab| Self::table(tab, kind).show_description);
            let mut rows = Self::kv_table(tab_id, kind, &pairs, window, cx);
            rows.show_description |= described == Some(true);
            if let Some(tab) = self.tab_mut(tab_id) {
                *Self::table_mut(tab, kind) = rows;
            }
        } else {
            let text = format_bulk(&pairs);
            let state = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx).rows(10).placeholder("name: value");
                state.set_value(text, window, cx);
                state
            });
            state.update(cx, |state, cx| state.focus(window, cx));
            let sub = cx.subscribe_in(&state, window, move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_tab_edited(tab_id, window, cx);
                }
            });
            if let Some(tab) = self.tab_mut(tab_id) {
                Self::table_mut(tab, kind).bulk = Some((state, sub));
            }
        }
        self.on_tab_edited(tab_id, window, cx);
    }
}
