//! How a key / value table looks: header row (with the buttons for the description column and bulk edit) and rows
//! with a drag handle, duplicate and delete shown on hover. Header and rows are one grid from edge to edge: check mark,
//! name, value, description, buttons. The handle is outside it, in the padding of the panel.

use crate::ui::ui_text_field::{ui_text_area, ui_text_field};
use super::super::Workbench;
use super::{KvRow, KvTable, TableKind};
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, button_icon, ui_icon_button};
use crate::ui::ui_toolbar::toolbar_toggle;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;

pub(super) const CHECK_W: f32 = 20.;
/// Two small buttons, in the header and in the rows: one under the other.
pub(super) const ACTIONS_W: f32 = 2. * control::SM + 4.;

#[derive(Clone)]
struct RowDrag {
    /// Says which workbench too: no two of them share a tab id.
    tab: u64,
    kind: TableKind,
    index: usize,
    label: SharedString,
}

impl Render for RowDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        div().px(space::MD).py(space::XS).rounded(px(radius::MD)).bg(tk.surface_raised).border_1().border_color(tk.border_strong).text_color(tk.text).child(self.label.clone())
    }
}

/// Lower-cased names that appear on more than one enabled row.
fn duplicates(table: &KvTable, cx: &App) -> HashSet<String> {
    let mut seen = HashSet::new();
    table.rows.iter().filter(|r| r.enabled).map(|r| r.key.read(cx).value().to_lowercase()).filter(|k| !k.is_empty() && !seen.insert(k.clone())).collect()
}

impl Workbench {
    pub(crate) fn render_kv_table(&self, tab_id: u64, kind: TableKind, table: &KvTable, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let id = |what: &str| SharedString::from(format!("kv-{what}-{tab_id}-{kind:?}"));
        // In the column of the row buttons.
        let tools = h_flex()
            .flex_none()
            .w(px(ACTIONS_W))
            .justify_end()
            .gap(space::XS)
            .when(!table.is_bulk(), |d| {
                d.child(toolbar_toggle(id("descriptions"), "description", table.show_description, "Description column", cx).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(tab) = this.tab_mut(tab_id) {
                        let table = Self::table_mut(tab, kind);
                        table.show_description = !table.show_description;
                        if kind == TableKind::Params {
                            tab.path_variables.show_description = tab.params.show_description;
                        }
                        cx.notify();
                    }
                })))
            })
            .child(toolbar_toggle(id("bulk"), "bulk-edit", table.is_bulk(), "Bulk edit as text", cx).on_click(cx.listener(move |this, _, window, cx| this.toggle_bulk(tab_id, kind, window, cx))));
        if let Some((text, _)) = &table.bulk {
            let help = div().flex_1().min_w_0().text_size(px(text_size::caption())).text_color(tk.text_tertiary).child("One \"name: value\" per line. Start a line with # to switch it off.");
            return v_flex().gap(space::SM).child(h_flex().items_center().child(help).child(tools)).child(ui_text_area(Textarea::new(text), cx));
        }
        let title = |text: &'static str| div().flex_1().min_w_0().px(space::MD).truncate().child(text);
        let header = h_flex()
            .gap(space::SM)
            .items_center()
            .pb(space::XXS)
            .border_b_1()
            .border_color(tk.border)
            .text_size(px(text_size::micro()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.text_tertiary)
            .child(div().flex_none().w(px(CHECK_W)).child("✓"))
            .child(title("NAME"))
            .child(title("VALUE"))
            .when(table.show_description, |d| d.child(title("DESCRIPTION")))
            .child(tools);
        let repeated = duplicates(table, cx);
        let last = table.rows.len().saturating_sub(1);
        let rows: Vec<AnyElement> = table
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let duplicate = kind != TableKind::Form && row.enabled && repeated.contains(&row.key.read(cx).value().to_lowercase()) && kind == TableKind::Headers;
                self.render_kv_line(tab_id, kind, index, row, index == last, table.show_description, duplicate, cx)
            })
            .collect();
        let list = v_flex().gap(space::XS).child(header).children(rows);
        v_flex().child(self.on_cell_actions(tab_id, kind, list, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_kv_line(&self, tab_id: u64, kind: TableKind, index: usize, row: &KvRow, is_last: bool, described: bool, duplicate: bool, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let name = |what: &str| SharedString::from(format!("kv-{what}-{tab_id}-{kind:?}-{index}"));
        let group = name("row");
        let cell = |input, line: Option<Hsla>, cx: &mut Context<Self>| {
            div().flex_1().min_w_0().child(ui_text_field(self.var_input(input, cx), ButtonSize::Md, cx).when_some(line, |field, line| field.border_color(line)))
        };
        let key_border = duplicate.then_some(tk.warning);
        let drag = RowDrag { tab: tab_id, kind, index, label: row.key.read(cx).value() };
        let actions = h_flex()
            .flex_none()
            .w(px(ACTIONS_W))
            .justify_end()
            .gap(space::XS)
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .child(ui_icon_button(name("copy"), "copy", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |this, _, window, cx| this.duplicate_kv_row(tab_id, kind, index, window, cx))))
            .child(ui_icon_button(name("delete"), "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |this, _, window, cx| this.remove_kv_row(tab_id, kind, index, window, cx))));
        h_flex()
            .id(name("line"))
            .group(group.clone())
            .relative()
            // Over the padding too: the handle stays visible while the pointer is on it.
            .ml(-space::LG)
            .pl(space::LG)
            .gap(space::SM)
            .items_center()
            .text_size(px(text_size::body()))
            .when(!row.enabled, |d| d.text_color(tk.text_tertiary))
            .child(
                div()
                    .id(name("handle"))
                    .absolute()
                    .left_0()
                    .w(space::LG)
                    .text_color(tk.text_tertiary)
                    .when(!is_last, |d| {
                        d.cursor_grab().invisible().group_hover(group, |s| s.visible()).child(button_icon("grip", icon::SM)).on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    }),
            )
            .child(div().flex_none().w(px(CHECK_W)).child(Checkbox::new(name("on")).checked(row.enabled).on_click(cx.listener(move |this, checked: &bool, window, cx| this.set_kv_enabled(tab_id, kind, index, *checked, window, cx)))))
            .child(cell(&row.key, key_border, cx))
            .child(cell(&row.value, None, cx))
            .when(described, |d| d.child(cell(&row.description, None, cx)))
            .child(if is_last { div().flex_none().w(px(ACTIONS_W)).into_any_element() } else { actions.into_any_element() })
            .drag_over::<RowDrag>(move |style, drag, _, _| if drag.tab == tab_id && drag.kind == kind { style.bg(tk.selected) } else { style })
            .on_drop(cx.listener(move |this, drag: &RowDrag, window, cx| {
                if drag.tab == tab_id && drag.kind == kind {
                    this.move_kv_row(tab_id, kind, drag.index, index, window, cx);
                }
            }))
            .into_any_element()
    }
}
