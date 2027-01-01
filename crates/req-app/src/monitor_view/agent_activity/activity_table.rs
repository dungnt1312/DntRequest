//! The table of tool calls: a fixed header over a virtual list, with a line above each chat turn.

use super::activity_text::{outcome_color, outcome_label, outcome_note, refused_without_project, who};
use super::{ActivityView, Line, PAGE_ROWS};
use crate::design_tokens::{DOT, ROW_H, TABLE_HEAD_H, icon, radius, space, text_size, tokens};
use crate::monitor_view::COMPACT_W;
use crate::monitor_view::monitor_project_picker::project_note;
use crate::monitor_view::monitor_format::{caller_color, row_time};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Fixed column widths; TARGET takes the rest.
const TIME_W: f32 = 80.;
const WHO_W: f32 = 200.;
const TOOL_W: f32 = 180.;
const OUTCOME_W: f32 = 210.;
const NARROW_OUTCOME_W: f32 = 80.;
const NOTE_W: f32 = 220.;

fn cell(width: f32) -> Div {
    div().flex_none().w(px(width)).min_w_0().truncate()
}

fn line() -> Div {
    h_flex().w_full().items_center().gap(space::MD).px(space::MD)
}

impl ActivityView {
    fn narrow(&self) -> bool {
        self.width < COMPACT_W
    }

    fn turn_line(&self, index: usize, calls: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let row = &self.rows[index];
        let turn = row.turn.unwrap_or_default();
        let undo = self.can_undo(row, cx).then(|| {
            let row = row.clone();
            ui_button(("activity-undo-turn", row.id as usize), ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
                .child(button_icon("refresh", icon::SM))
                .child("Undo turn")
                .on_click(cx.listener(move |this, _, _, cx| this.undo(&row, cx)))
        });
        line()
            .id(("activity-turn", row.id as usize))
            .h(px(ROW_H))
            .border_b_1()
            .border_color(tk.divider)
            .bg(tk.surface)
            .text_size(px(text_size::caption()))
            .child(div().flex_none().size(px(DOT)).rounded_full().bg(caller_color("chat", cx)))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(format!("AI chat, turn {turn} · {calls} {}", if calls == 1 { "call" } else { "calls" })))
            .children(undo)
    }

    fn call_line(&self, index: usize, now: u64, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let row = &self.rows[index];
        let (id, narrow) = (row.id, self.narrow());
        let selected = self.drawer.as_ref().is_some_and(|drawer| drawer.row.id == id);
        line()
            .id(("activity-row", id as usize))
            .h(px(ROW_H))
            .border_b_1()
            .border_color(tk.divider)
            .cursor_pointer()
            .text_size(px(text_size::caption()))
            .when(selected, |d| d.bg(tk.selected))
            .when(!selected, |d| d.hover(|s| s.bg(tk.hover)))
            .child(cell(TIME_W).text_color(tk.text_secondary).child(row_time(row.at_ms, now)))
            .child(
                h_flex()
                    .flex_none()
                    .w(px(if narrow { 10. } else { WHO_W }))
                    .gap(space::XS)
                    .items_center()
                    .child(div().flex_none().size(px(DOT)).rounded_full().bg(caller_color(&row.caller, cx)))
                    .children((!narrow).then(|| div().min_w_0().truncate().child(who(row)))),
            )
            .child(cell(TOOL_W).child(row.tool.clone()))
            .child(div().flex_1().min_w_0().truncate().child(row.target.clone().unwrap_or_default()))
            .children(project_note(row.project.as_ref(), self.project.is_none(), cx).filter(|_| !narrow && !refused_without_project(row)).map(|note| div().min_w_0().max_w(px(NOTE_W)).truncate().text_color(tk.text_tertiary).child(note)))
            .child(
                h_flex()
                    .flex_none()
                    .w(px(if narrow { NARROW_OUTCOME_W } else { OUTCOME_W }))
                    .min_w_0()
                    .gap(space::XS)
                    .child(div().flex_none().text_color(outcome_color(&row.outcome, cx)).font_weight(FontWeight::SEMIBOLD).child(outcome_label(&row.outcome).to_string()))
                    .children(outcome_note(row).filter(|_| !narrow).map(|note| div().min_w_0().truncate().text_color(tk.text_secondary).child(note))),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_drawer(id, cx)))
    }

    /// More rows once the last ones come into sight.
    fn on_lines_shown(&mut self, end: usize, cx: &mut Context<Self>) {
        if end + 20 >= self.lines.len() && (self.rows.len() as u64) < self.total && self.rows.len() >= self.limit as usize {
            self.limit += PAGE_ROWS;
            self.reload(cx);
        }
    }

    pub(super) fn render_table(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let narrow = self.narrow();
        let header = line()
            .flex_none()
            .h(px(TABLE_HEAD_H))
            .border_b_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .text_size(px(text_size::micro()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.text_secondary)
            .child(cell(TIME_W).child("TIME"))
            .child(if narrow { cell(10.) } else { cell(WHO_W).child("WHO") })
            .child(cell(TOOL_W).child("TOOL"))
            .child(div().flex_1().min_w_0().truncate().child("TARGET"))
            .child(cell(if narrow { NARROW_OUTCOME_W } else { OUTCOME_W }).child("OUTCOME"));
        let body = if self.lines.is_empty() {
            let text = match (self.loaded, self.filters.is_empty()) {
                (false, _) => "Loading…",
                (true, true) => "No agent has done anything in this time range.",
                (true, false) => "No call matches these filters.",
            };
            v_flex().flex_1().items_center().justify_center().text_color(tk.text_tertiary).child(text).into_any_element()
        } else {
            uniform_list(
                "activity-rows",
                self.lines.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    this.on_lines_shown(range.end, cx);
                    let now = req_core::app_paths::now_ms();
                    let lines: Vec<Line> = this.lines.get(range).unwrap_or_default().to_vec();
                    lines
                        .into_iter()
                        .map(|line| match line {
                            Line::Turn(index, calls) => this.turn_line(index, calls, cx),
                            Line::Call(index) => this.call_line(index, now, cx),
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .into_any_element()
        };
        v_flex().flex_1().min_h(px(80.)).overflow_hidden().rounded(px(radius::LG)).border_1().border_color(tk.border).child(header).child(body)
    }
}
