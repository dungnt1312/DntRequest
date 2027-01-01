//! "Path variables" below the query params: one row for each `:name` in the path of the URL. The names follow the URL
//! and cannot be typed here; value and description can. Same grid as the table of query params, whose button
//! shows the descriptions of both, without check marks and row buttons.

use super::super::Workbench;
use super::super::request_tab::{RequestTab, Section};
use super::row_view::{ACTIONS_W, CHECK_W};
use super::{KvRow, KvTable, TableKind};
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::ui_text_field;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::request_model::KeyValue;
use req_core::url_path_variables::{carried_over, path_variable_names};

/// Of the first row without a value.
fn first_empty(table: &KvTable, cx: &App) -> Option<usize> {
    table.rows.iter().position(|row| row.value.read(cx).value().trim().is_empty())
}

impl RequestTab {
    /// Nothing can be sent as long as this is so.
    pub(crate) fn lacks_path_value(&self, cx: &App) -> bool {
        first_empty(&self.path_variables, cx).is_some()
    }
}

impl Workbench {
    pub(crate) fn path_variables_table(tab_id: u64, rows: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) -> KvTable {
        KvTable {
            rows: rows.iter().map(|row| Self::kv_row(tab_id, TableKind::Path, row, window, cx)).collect(),
            bulk: None,
            show_description: rows.iter().any(|row| !row.description.is_empty()),
        }
    }

    /// After an edit of the URL: rows come and go with their segment. A renamed one keeps what was typed.
    pub(crate) fn follow_url(tab: &mut RequestTab, window: &mut Window, cx: &mut Context<Self>) {
        let url = tab.url.read(cx).value();
        let names = path_variable_names(url.trim());
        let known: Vec<String> = tab.path_variables.rows.iter().map(|row| row.key.read(cx).value().to_string()).collect();
        if names == known {
            return;
        }
        let mut old: Vec<Option<KvRow>> = std::mem::take(&mut tab.path_variables.rows).into_iter().map(Some).collect();
        for (name, from) in names.iter().zip(carried_over(&names, &known)) {
            let row = from.and_then(|at| old[at].take()).unwrap_or_else(|| Self::kv_row(tab.id, TableKind::Path, &KeyValue::default(), window, cx));
            if row.key.read(cx).value() != *name {
                let name = name.to_string();
                row.key.update(cx, |key, cx| key.set_value(name, window, cx));
            }
            tab.path_variables.rows.push(row);
        }
    }

    /// Before a send: `false` = a path variable has no value. Its field is shown then, ready to be filled in.
    pub(crate) fn has_path_values(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.tab_mut(id) else { return false };
        let Some(at) = first_empty(&tab.path_variables, cx) else { return true };
        tab.section = Section::Params;
        let row = &tab.path_variables.rows[at];
        ui_toast::show(Toast::error(format!("Not sent: the path variable :{} has no value", row.key.read(cx).value())), cx);
        row.value.clone().update(cx, |value, cx| value.focus(window, cx));
        cx.notify();
        false
    }

    pub(crate) fn render_path_variables(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Option<Div> {
        let table = &tab.path_variables;
        if table.rows.is_empty() {
            return None;
        }
        let (tk, described) = (tokens(cx), table.show_description);
        // The padding is inside: on the column itself it would make it wider than those of the fields.
        let text = |text: SharedString| div().flex_1().min_w_0().child(div().px(space::MD).truncate().child(text));
        let header = h_flex()
            .gap(space::SM)
            .items_center()
            .pb(space::XXS)
            .border_b_1()
            .border_color(tk.border)
            .text_size(px(text_size::micro()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.text_tertiary)
            .child(div().flex_none().w(px(CHECK_W)))
            .child(text("PATH VARIABLES".into()))
            .child(text("VALUE".into()))
            .when(described, |d| d.child(text("DESCRIPTION".into())))
            .child(div().flex_none().w(px(ACTIONS_W)));
        let cell = |input, cx: &mut Context<Self>| div().flex_1().min_w_0().child(ui_text_field(self.var_input(input, cx), ButtonSize::Md, cx));
        let rows: Vec<_> = table
            .rows
            .iter()
            .map(|row| {
                h_flex()
                    .gap(space::SM)
                    .items_center()
                    .text_size(px(text_size::body()))
                    .child(div().flex_none().w(px(CHECK_W)))
                    .child(text(format!(":{}", row.key.read(cx).value()).into()))
                    .child(cell(&row.value, cx))
                    .when(described, |d| d.child(cell(&row.description, cx)))
                    .child(div().flex_none().w(px(ACTIONS_W)))
            })
            .collect();
        let list = v_flex().gap(space::XS).child(header).children(rows);
        Some(div().pt(space::LG).child(self.on_cell_actions(tab.id, TableKind::Path, list, cx)))
    }
}
