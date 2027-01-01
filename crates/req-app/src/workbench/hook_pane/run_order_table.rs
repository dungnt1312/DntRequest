//! "Run order": every hook around the request in the order they run, with where it is from, whether it may run, and a
//! check mark for the inherited ones of a request.

use super::super::settings_page::{Col, caption, cell, section, table_head, table_line};
use super::{HookPane, HookPaneEvent};
use crate::design_tokens::{control, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_toolbar::{tip, toolbar_button};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::hook_editor_state::{RunState, RunsRow};
use req_core::hook_review::slot_title;
use req_core::shown_text::one_line;

const NUMBER: Col = Col::Fixed(20.);
const WHEN: Col = Col::Share(36.);
const FROM: Col = Col::Share(42.);
const STATUS: Col = Col::Fixed(84.);
const OPEN: Col = Col::Fixed(control::SM);
const MAX_NAME_CHARS: usize = 300;

fn state_text(state: RunState, cx: &App) -> (&'static str, Hsla) {
    let tk = tokens(cx);
    match state {
        RunState::Approved => ("Runs", tk.success),
        RunState::Waiting => ("Needs review", tk.warning),
        RunState::Skipped => ("Skipped", tk.text_tertiary),
        RunState::Typed => ("Not saved", tk.accent_text),
    }
}

/// Whose hook it is, for the user. `own`: what the pane belongs to.
fn source(row: &RunsRow, own: &'static str) -> String {
    match &row.from {
        Some(folder) if folder.parent().is_none() => format!("Collection {}", one_line(folder.as_str(), MAX_NAME_CHARS)),
        Some(folder) => format!("Folder {}", one_line(folder.as_str(), MAX_NAME_CHARS)),
        None => own.into(),
    }
}

impl HookPane {
    fn own_name(&self) -> &'static str {
        match &self.item {
            _ if self.is_request => "This request",
            Some(folder) if folder.parent().is_none() => "This collection",
            _ => "This folder",
        }
    }

    fn render_run(&self, index: usize, row: &RunsRow, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let (label, color) = state_text(row.state, cx);
        let runs = row.state != RunState::Skipped;
        let switch = row.from.is_some().then(|| {
            let place = row.place.clone();
            div()
                .id(("hook-runs-tip", index))
                .tooltip(tip(if runs { "Leave it out for this request" } else { "Run it for this request" }))
                .child(Checkbox::new(("hook-runs", index)).checked(runs).on_click(cx.listener(move |this, on: &bool, _, cx| this.set_runs(&place, *on, cx))))
        });
        let open = row.from.clone().map(|folder| {
            toolbar_button(("hook-open", index), "external-link", "Open the hooks of the folder", ButtonSize::Sm, cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(HookPaneEvent::OpenFolder(folder.clone()))))
        });
        table_line(cx)
            .when(!runs, |d| d.text_color(tk.text_tertiary))
            .when(self.is_request, |d| d.child(cell(NUMBER).children(switch)))
            .child(cell(NUMBER).text_color(tk.text_secondary).child((index + 1).to_string()))
            .child(cell(WHEN).truncate().child(slot_title(row.place.slot())))
            .child(cell(FROM).truncate().text_color(tk.text_secondary).child(source(row, self.own_name())))
            .child(cell(STATUS).truncate().text_color(color).child(label))
            .child(cell(OPEN).children(open))
    }

    pub(super) fn render_run_order(&self, cx: &mut Context<Self>) -> Div {
        let block = section("Run order", "Collection first, then folders, then the request.", cx);
        if self.rows.is_empty() {
            let nothing = if self.is_request { "No hook runs around this request." } else { "No hook runs around the requests in here yet." };
            return block.child(caption(nothing, tokens(cx).text_secondary));
        }
        let mut columns: Vec<(SharedString, Col)> = [("", NUMBER), ("WHEN", WHEN), ("FROM", FROM), ("STATUS", STATUS), ("", OPEN)].map(|(title, col)| (title.into(), col)).into();
        if self.is_request {
            columns.insert(0, ("".into(), NUMBER));
        }
        let rows: Vec<Div> = self.rows.iter().enumerate().map(|(index, row)| self.render_run(index, row, cx)).collect();
        block.child(v_flex().w_full().child(table_head(columns, cx)).children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::source;
    use req_core::hook_editor_state::{RunState, RunsRow};
    use req_core::item_path::ItemPath;
    use req_core::request_hooks::{HookPlace, HookSlot};

    #[test]
    fn a_row_says_whose_hook_it_is() {
        let path = |text: &str| ItemPath::parse(text).unwrap();
        let row = |from: Option<&str>| RunsRow { place: HookPlace::request(&path("shop/a"), HookSlot::Before), state: RunState::Approved, from: from.map(path) };
        assert_eq!(source(&row(Some("shop")), "This request"), "Collection shop");
        assert_eq!(source(&row(Some("shop/auth")), "This request"), "Folder shop/auth");
        assert_eq!(source(&row(None), "This folder"), "This folder");
    }
}
