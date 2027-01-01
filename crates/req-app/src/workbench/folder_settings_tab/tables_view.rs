//! The headers and the variables of a folder. The last row is empty: what is typed there becomes one of them.

use super::super::name_value_table::{NameValueCells, NameValueTable};
use super::super::settings_page::{caption, section};
use super::inputs::Row;
use super::view::variable_cell;
use super::{FolderSettingsView, Table};
use crate::design_tokens::tokens;
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::v_flex;
use gpui_kit::*;

/// Of a folder variable: said wherever one is made.
const WINS: &str = "It wins over a visible variable of the same name in an environment.";

impl FolderSettingsView {
    fn render_row(&self, table: Table, grid: NameValueTable, row: &Row, is_last: bool, cx: &mut Context<Self>) -> Div {
        let id = row.id;
        let name = |what: &str| SharedString::from(format!("folder-{what}-{table:?}-{id}"));
        let is_new = is_last && row.is_empty(cx);
        let check = (!is_new).then(|| {
            Checkbox::new(name("on")).checked(row.enabled).on_click(cx.listener(move |this, on: &bool, _, cx| {
                if let Some(row) = this.table_mut(table).iter_mut().find(|r| r.id == id) {
                    row.enabled = *on;
                }
                this.save_now(cx);
                cx.notify();
            }))
        });
        let delete = (!is_new).then(|| {
            toolbar_button(name("delete"), "close", "Delete", ButtonSize::Md, cx).on_click(cx.listener(move |this, _, window, cx| {
                this.table_mut(table).retain(|r| r.id != id);
                this.add_empty_rows(window, cx);
                this.save_now(cx);
                cx.notify();
            }))
        });
        grid.row(NameValueCells {
            check: check.map(IntoElement::into_any_element),
            name: variable_cell(&row.key, cx).into_any_element(),
            kind: None,
            value: variable_cell(&row.value, cx).into_any_element(),
            delete: delete.map(IntoElement::into_any_element),
        })
    }

    pub(super) fn render_table(&self, table: Table, cx: &mut Context<Self>) -> Div {
        let (grid, rows) = match table {
            Table::Headers => (NameValueTable::HEADERS, &self.inputs.headers),
            Table::Variables => (NameValueTable::VARIABLES, &self.inputs.variables),
        };
        let grid = grid.narrow(self.is_narrow());
        let block = match table {
            Table::Headers => section("Headers", "Added to every request that does not set the header itself.", cx),
            Table::Variables if self.is_collection() => section("All environments", format!("Same value whichever environment is selected. Always readable by agents. {WINS}"), cx),
            Table::Variables => section("Variables", format!("For requests in this folder. Always readable by agents. {WINS}"), cx),
        };
        let last = rows.len().saturating_sub(1);
        let rows: Vec<_> = rows.iter().enumerate().map(|(index, row)| self.render_row(table, grid, row, index == last, cx)).collect();
        let ignored = (table == Table::Variables && !self.ignored.is_empty()).then(|| {
            let text = format!("Without effect: {}. A secret of an environment has the same name, or the app fills it in itself. Rename the variable to use it.", self.ignored.join(", "));
            caption(text, tokens(cx).warning)
        });
        block.children(ignored).child(v_flex().w_full().children(grid.head(cx)).children(rows))
    }
}