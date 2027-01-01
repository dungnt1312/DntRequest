//! Tree view: JSON as collapsible rows (key, type badge, value) on a virtual list, with "Copy
//! value" and "Copy path" on the hovered row. Built on the background executor.

use super::super::WorkbenchEvent;
use super::super::response_state::ResponsePanel;
use super::body_pretty::code_box;
use super::{mono, note, row_height};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::json_tree_rows::{EXPAND_ALL_LIMIT, JsonKind, JsonTree, value_text};
use std::sync::Arc;

/// Open levels of a freshly shown tree.
const OPEN_DEPTH: u16 = 2;

impl ResponsePanel {
    /// The tree on screen: a JSONPath's matches, else the whole document.
    fn current_tree(&self) -> Option<&JsonTree> {
        match &self.filtered {
            Some(Ok(found)) if found.tree.is_some() => found.tree.as_ref(),
            _ => self.tree.tree.as_deref(),
        }
    }

    pub(super) fn prepare_tree(&mut self, cx: &mut Context<Self>) {
        let Some(json) = self.analyzed().and_then(|b| b.json.clone()) else { return };
        if self.tree.tree.is_none() {
            if !std::mem::replace(&mut self.tree.building, true) {
                let task = cx.background_spawn(async move {
                    let tree = JsonTree::build([("$".to_string(), &*json)]);
                    let expanded = tree.expanded_to(OPEN_DEPTH);
                    (Arc::new(tree), expanded)
                });
                let response = self.shown.as_ref().map(|s| Arc::as_ptr(&s.data) as usize);
                cx.spawn(async move |this, cx| {
                    let (tree, expanded) = task.await;
                    this.update(cx, |this, cx| {
                        // A newer response owns the view by now.
                        if this.shown.as_ref().map(|s| Arc::as_ptr(&s.data) as usize) != response {
                            return;
                        }
                        this.tree.tree = Some(tree);
                        // A JSONPath result on screen keeps its own folding.
                        if !matches!(&this.filtered, Some(Ok(found)) if found.tree.is_some()) {
                            this.tree.expanded = expanded;
                        }
                        this.reset_tree_rows(cx);
                    })
                    .ok();
                })
                .detach();
            }
        }
        self.reset_tree_rows(cx);
    }

    /// Recomputes the listed rows after the tree, the folding or the filter changed.
    pub(super) fn reset_tree_rows(&mut self, cx: &mut Context<Self>) {
        let needle = match &self.filtered {
            Some(Ok(found)) if found.tree.is_none() => Some(self.filter.read(cx).value().trim().to_lowercase()),
            _ => None,
        };
        self.tree.keep = needle.zip(self.current_tree()).map(|(needle, tree)| tree.matching(&needle).0);
        let expanded = &self.tree.expanded;
        let visible = self.current_tree().map(|tree| tree.visible(expanded, self.tree.keep.as_deref())).unwrap_or_default();
        self.tree.visible = visible;
        cx.notify();
    }

    fn toggle_row(&mut self, row: u32, cx: &mut Context<Self>) {
        if !self.tree.expanded.remove(&row) {
            self.tree.expanded.insert(row);
        }
        self.reset_tree_rows(cx);
    }

    fn expand_all(&mut self, cx: &mut Context<Self>) {
        let Some((expanded, complete)) = self.current_tree().map(JsonTree::expand_all) else { return };
        self.tree.expanded = expanded;
        self.reset_tree_rows(cx);
        if !complete {
            ui_toast::show(Toast::info(format!("Opened as many levels as stay under {EXPAND_ALL_LIMIT} rows")), cx);
        }
    }

    fn copy_from_row(&mut self, row: usize, value: bool, cx: &mut Context<Self>) {
        let Some(path) = self.current_tree().map(|tree| tree.path(row)) else { return };
        let text = match (value, self.analyzed().and_then(|b| b.json.clone())) {
            (false, _) => Some(path),
            (true, Some(json)) => value_text(&json, &path),
            (true, None) => None,
        };
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            ui_toast::show(Toast::success(if value { "Value copied" } else { "Path copied" }), cx);
        }
    }

    /// The Monitor's panel form for the number at `path`.
    pub(super) fn chart_value(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(request) = self.request_path(cx).filter(|path| path.parent().is_some()) else {
            return ui_toast::show(Toast::info("Save the request in a collection first: a panel follows a saved request"), cx);
        };
        self.workbench.update(cx, |_, cx| cx.emit(WorkbenchEvent::ChartValue { request: request.as_str().to_string(), path })).ok();
    }

    fn tree_row(&self, row: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let tk = tokens(cx);
        let tree = self.current_tree()?;
        let node = tree.rows.get(row)?;
        let open = self.tree.keep.is_some() || self.tree.expanded.contains(&(row as u32));
        let arrow = div().flex_none().w(px(14.)).text_color(tk.text_secondary).when(node.has_children(row), |d| d.child(button_icon(if open { "chevron-down" } else { "chevron-right" }, icon::SM)));
        let color = match node.kind {
            JsonKind::String => tk.success,
            JsonKind::Number => tk.accent_text,
            JsonKind::Bool => tk.method_put,
            _ => tk.text_secondary,
        };
        let group = SharedString::from(format!("json-row-{row}"));
        let action = |id: &'static str, label: &'static str, value: bool, cx: &mut Context<Self>| {
            ui_button((id, row), ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).h(row_height()).child(label).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy_from_row(row, value, cx);
            }))
        };
        // A number, also one written as text.
        let is_number = node.kind == JsonKind::Number || (node.kind == JsonKind::String && node.summary.trim_matches('"').trim().parse::<f64>().is_ok());
        let chart = is_number.then(|| {
            ui_button(("json-chart-value", row), ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).h(row_height()).child("Chart this value…").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(path) = this.current_tree().map(|tree| tree.path(row)) {
                    this.chart_value(path, cx);
                }
            }))
        });
        let actions = h_flex().flex_none().invisible().group_hover(group.clone(), |s| s.visible()).child(action("json-copy-value", "Copy value", true, cx)).child(action("json-copy-path", "Copy path", false, cx)).children(chart);
        Some(
            h_flex()
                .id(("json-row", row))
                .group(group)
                .h(row_height())
                .w_full()
                .items_center()
                .gap(space::SM)
                .pl(px(4. + f32::from(node.depth) * 14.))
                .rounded(px(radius::SM))
                .hover(|s| s.bg(tk.hover))
                .child(arrow)
                .child(div().flex_none().max_w(px(320.)).truncate().font_weight(FontWeight::MEDIUM).child(node.key()))
                .child(div().flex_none().px(space::XS).rounded_full().bg(tk.fill_secondary).text_color(tk.text_secondary).text_size(px(text_size::micro())).child(node.kind.label()))
                .child(div().flex_1().min_w_0().truncate().text_color(color).child(node.summary.clone()))
                .child(actions)
                .when(node.kind.is_container(), |d| d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.toggle_row(row as u32, cx)))),
        )
    }

    pub(super) fn render_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(tree) = self.current_tree() else { return note("Building the tree…", cx).into_any_element() };
        if self.tree.visible.is_empty() {
            return note("No match.", cx).into_any_element();
        }
        let tool = |id: &'static str, label: &'static str, cx: &mut Context<Self>| ui_button(id, ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(label);
        let tools = h_flex()
            .flex_none()
            .gap(space::SM)
            .items_center()
            .child(tool("json-expand-all", "Expand all", cx).on_click(cx.listener(|this, _, _, cx| this.expand_all(cx))))
            .child(tool("json-collapse-all", "Collapse all", cx).on_click(cx.listener(|this, _, _, cx| {
                this.tree.expanded = [0].into();
                this.reset_tree_rows(cx);
            })))
            .children(tree.truncated.then(|| note("Very large document: the tree shows its first part only.", cx)));
        let list = uniform_list(
            "json-tree",
            self.tree.visible.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|i| this.tree.visible.get(i).copied()).filter_map(|row| this.tree_row(row as usize, cx)).collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .min_h_0();
        v_flex().size_full().gap(space::SM).child(tools).child(div().flex_1().min_h_0().child(mono(code_box(cx), cx).p(space::XS).child(list))).into_any_element()
    }
}
