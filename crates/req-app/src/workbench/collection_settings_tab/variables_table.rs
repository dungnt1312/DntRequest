//! The variables of an environment: on, name, type, value with its buttons inside, delete. A secret value shows as dots;
//! only the user can reveal or copy it. The last row is empty and becomes a variable when something is typed in it.

use super::super::name_value_table::{NameValueCells, NameValueTable};
use super::super::settings_page::{caption, read_cell, text_cell};
use super::CollectionSettingsView;
use super::variable_editor::Row;
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, icon, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl CollectionSettingsView {
    pub(super) fn render_variables(&self, cx: &mut Context<Self>) -> Div {
        let Some(editor) = &self.editor else { return div() };
        let grid = NameValueTable::ENVIRONMENT.narrow(self.environment_width() < EDITOR_PANEL_NARROW_W);
        let ignored = (!self.ignored.is_empty()).then(|| {
            let list: Vec<String> = self.ignored.iter().map(|(folder, name)| format!("{name} (folder {folder})")).collect();
            caption(format!("These folder variables no longer have an effect, because a secret has the same name: {}. The secret is sent.", list.join(", ")), tokens(cx).warning)
        });
        // A narrow panel has a button instead of the empty row.
        let last = editor.rows.last().filter(|row| row.is_empty(cx)).map(|row| row.id);
        let hidden = last.filter(|id| grid.narrow && self.adding != Some(*id));
        let rows: Vec<_> = editor.rows.iter().filter(|row| hidden != Some(row.id)).map(|row| self.render_variable(grid, row, last == Some(row.id), cx)).collect();
        let add = hidden.map(|_| {
            h_flex().pt(crate::design_tokens::space::MD).child(ui_button("variable-add", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("plus", icon::MD)).child("Add variable").on_click(cx.listener(|this, _, window, cx| this.show_empty_row(window, cx))))
        });
        v_flex().w_full().children(ignored).children(grid.head(cx)).children(rows).children(add)
    }

    fn toggle_reveal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row_mut(id) else { return };
        row.revealed = !row.revealed;
        let (value, masked) = (row.value.clone(), !row.revealed);
        value.update(cx, |state, cx| state.set_masked(masked, window, cx));
        cx.notify();
    }

    fn copy_value(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(row) = self.row_mut(id) else { return };
        let (key, value) = (row.key.clone(), row.value.clone());
        cx.write_to_clipboard(ClipboardItem::new_string(value.read(cx).value().to_string()));
        ui_toast::show(Toast::success(format!("Value of {} copied", key.read(cx).value())), cx);
    }

    fn render_value(&self, row: &Row, is_new: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = row.id;
        if let Some((text, color)) = self.command_summary(row, cx) {
            return read_cell(text, color, Some(h_flex().child(self.render_command_edit(id, cx))), cx).into_any_element();
        }
        let tools = (!is_new).then(|| {
            let reveal = row.secret.then(|| {
                let (glyph, text) = if row.revealed { ("eye-off", "Hide the value") } else { ("eye", "Show the value") };
                toolbar_button(("variable-reveal", id as usize), glyph, text, ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, window, cx| this.toggle_reveal(id, window, cx)))
            });
            let copy = toolbar_button(("variable-copy", id as usize), "copy", "Copy the value", ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, _, cx| this.copy_value(id, cx)));
            h_flex().children(reveal).child(copy)
        });
        text_cell(&row.value, tools, cx).into_any_element()
    }

    fn render_variable(&self, grid: NameValueTable, row: &Row, is_new: bool, cx: &mut Context<Self>) -> Div {
        let id = row.id;
        let check = (!is_new).then(|| {
            Checkbox::new(("variable-on", id as usize)).checked(row.enabled).on_click(cx.listener(move |this, on: &bool, window, cx| {
                if let Some(row) = this.row_mut(id) {
                    row.enabled = *on;
                }
                this.save_and_refresh(window, cx);
            }))
        });
        let delete = (!is_new).then(|| toolbar_button(("variable-delete", id as usize), "close", "Delete the variable", ButtonSize::Md, cx).on_click(cx.listener(move |this, _, window, cx| this.remove_row(id, window, cx))));
        let line = grid.row(NameValueCells {
            check: check.map(IntoElement::into_any_element),
            name: text_cell(&row.key, None, cx).into_any_element(),
            kind: (!is_new).then(|| self.render_type(row, cx).into_any_element()),
            value: self.render_value(row, is_new, cx),
            delete: delete.map(IntoElement::into_any_element),
        });
        // Under the name, up to the end of the value.
        let below = self.render_below(row, cx);
        v_flex().flex_none().w_full().child(line).when(!below.is_empty(), |d| d.child(v_flex().gap(crate::design_tokens::space::XS).pl(grid.indent()).pb(crate::design_tokens::space::MD).children(below)))
    }
}
