//! The request log table: a fixed header over a virtual list that loads more rows as it scrolls.

use super::MonitorView;
use super::hook_requests::sent_by_text;
use super::monitor_project_picker::project_note;
use super::monitor_format::{caller_color, caller_text, duration, method_color, row_time, size, status_chip};
use crate::design_tokens::{DOT, ROW_H, TABLE_HEAD_H, radius, space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::request_log_query::LogRow;


/// Fixed column widths; REQUEST takes the rest.
const TIME_W: f32 = 80.;
const CALLER_W: f32 = 210.;
const METHOD_W: f32 = 52.;
const STATUS_W: f32 = 74.;
const DURATION_W: f32 = 64.;
const SIZE_W: f32 = 62.;
const NOTE_W: f32 = 220.;
const SENT_BY_W: f32 = 320.;

fn cell(width: f32) -> Div {
    div().flex_none().w(px(width)).min_w_0().truncate()
}

fn line() -> Div {
    h_flex().w_full().items_center().gap(space::MD).px(space::MD)
}

impl MonitorView {
    /// Columns left out when the view is narrow: (duration and size, method).
    fn hidden_columns(&self) -> (bool, bool) {
        (self.width < super::COMPACT_W, self.width < 420.)
    }

    fn render_row(&self, row: &LogRow, now: u64, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let id = row.id;
        let (status, color) = status_chip(row.status, &row.outcome, cx);
        let request = row.item_path.clone().unwrap_or_else(|| row.url.clone());
        let request = if row.sent_by_hook.is_some() { format!("↳ {request}") } else { request };
        let (narrow, tiny) = self.hidden_columns();
        let selected = self.drawer.as_ref().is_some_and(|d| d.id == id);
        line()
            .id(("log-row", id as usize))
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
                    .w(px(if narrow { 10. } else { CALLER_W }))
                    .gap(space::XS)
                    .items_center()
                    .child(div().flex_none().size(px(DOT)).rounded_full().bg(caller_color(&row.caller, cx)))
                    .children((!narrow).then(|| div().min_w_0().truncate().child(caller_text(&row.caller, row.caller_detail.as_deref())))),
            )
            .children((!tiny).then(|| cell(METHOD_W).font_weight(FontWeight::BOLD).text_size(px(text_size::micro())).text_color(method_color(&row.method, cx)).child(row.method.clone())))
            .child(div().flex_1().min_w_0().truncate().child(request))
            .children(sent_by_text(row).filter(|_| !narrow).map(|by| div().flex_none().max_w(px(SENT_BY_W)).truncate().text_color(tk.text_tertiary).child(by)))
            .children(project_note(row.project.as_ref(), self.workspace.is_none(), cx).filter(|_| !narrow).map(|note| div().flex_none().max_w(px(NOTE_W)).truncate().text_color(tk.text_tertiary).child(note)))
            .child(cell(STATUS_W).child(div().flex().child(div().px(space::SM).rounded_full().bg(tk.fill_secondary).text_color(color).text_size(px(text_size::micro())).font_weight(FontWeight::SEMIBOLD).child(status))))
            .children((!narrow).then(|| cell(DURATION_W).text_right().text_color(tk.text_secondary).child(duration(row.duration_ms))))
            .children((!narrow).then(|| cell(SIZE_W).text_right().text_color(tk.text_secondary).child(size(row.response_bytes))))
            .on_click(cx.listener(move |this, _, window, cx| this.open_drawer(id, window, cx)))
    }

    pub(super) fn render_table(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let (narrow, tiny) = self.hidden_columns();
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
            .child(if narrow { cell(10.) } else { cell(CALLER_W).child("CALLER") })
            .children((!tiny).then(|| cell(METHOD_W).child("METHOD")))
            .child(div().flex_1().min_w_0().truncate().child("REQUEST"))
            .child(cell(STATUS_W).child("STATUS"))
            .children((!narrow).then(|| cell(DURATION_W).text_right().child("DURATION")))
            .children((!narrow).then(|| cell(SIZE_W).text_right().child("SIZE")));
        let body = if self.rows.is_empty() {
            let text = match (self.loaded, self.filters.is_empty()) {
                (false, _) => "Loading…",
                (true, true) if self.data.kpis.requests == 0 => "No requests logged yet.",
                _ => "No request matches these filters.",
            };
            v_flex().flex_1().items_center().justify_center().text_color(tk.text_tertiary).child(text).into_any_element()
        } else {
            uniform_list(
                "log-rows",
                self.rows.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    this.on_rows_shown(range.clone(), cx);
                    let now = req_core::app_paths::now_ms();
                    range.filter_map(|i| this.rows.get(i).map(|row| this.render_row(row, now, cx))).collect::<Vec<_>>()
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
