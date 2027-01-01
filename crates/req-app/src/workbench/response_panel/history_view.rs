//! The last responses of a request from the request log, and the diff of two of them. The log is
//! masked, so these are too.

use super::super::response_state::{Aside, ResponsePanel};
use super::diff_view::diff_list;
use super::{fmt_size, note};
use super::status_bar::status_tone;
use crate::design_tokens::{icon, radius, space, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_layout::{time_ago, toggle_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_query::LogDetail;
use req_core::response_history_diff::diff_responses;
use req_core::text_diff::{DiffLine, diff_stats};
use std::sync::Arc;

const HISTORY_ROWS: u32 = 10;

pub(crate) struct History {
    /// `None` while loading.
    pub entries: Option<Result<Arc<Vec<LogDetail>>, String>>,
    /// Rows compared: `old` against `new`.
    pub old: usize,
    pub new: usize,
    pub diff: Arc<Vec<DiffLine>>,
}

impl ResponsePanel {
    pub(crate) fn open_history(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.request_path(cx) else { return };
        let Some(ws) = self.workbench.upgrade().and_then(|workbench| workbench.read(cx).workspace()) else { return };
        self.aside = Some(Aside::History(History { entries: None, old: 1, new: 0, diff: Default::default() }));
        cx.notify();
        let log = crate::request_log_service::handle(cx);
        let task = cx.background_spawn(async move {
            let log = log.open()?;
            // The send that just ended may still be queued.
            log.flush();
            let filter = LogFilter { item_path: Some(path.as_str().to_string()), ..LogFilter::of_user(ProjectKey::of(&ws)) };
            let read = || -> anyhow::Result<Vec<LogDetail>> {
                let rows = log.query(&filter, HISTORY_ROWS, 0)?;
                rows.iter().filter_map(|row| log.detail(row.id).transpose()).collect()
            };
            read().map(Arc::new).map_err(|err| format!("{err:#}"))
        });
        cx.spawn(async move |this, cx| {
            let entries = task.await;
            this.update(cx, |this, cx| {
                let Some(Aside::History(history)) = &mut this.aside else { return };
                history.old = entries.as_ref().map_or(0, |list| 1.min(list.len().saturating_sub(1)));
                history.entries = Some(entries);
                this.compare(cx);
            })
            .ok();
        })
        .detach();
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(Aside::History(history)) = &self.aside else { return };
        let Some(Ok(entries)) = history.entries.clone() else { return };
        let (old, new) = (history.old, history.new);
        let task = cx.background_spawn(async move { entries.get(old).zip(entries.get(new)).map(|(a, b)| diff_responses(a, b)).unwrap_or_default() });
        cx.spawn(async move |this, cx| {
            let diff = task.await;
            this.update(cx, |this, cx| {
                if let Some(Aside::History(history)) = &mut this.aside
                    && (history.old, history.new) == (old, new)
                {
                    history.diff = Arc::new(diff);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn pick(&mut self, row: usize, as_new: bool, cx: &mut Context<Self>) {
        if let Some(Aside::History(history)) = &mut self.aside {
            if as_new {
                history.new = row;
            } else {
                history.old = row;
            }
        }
        self.compare(cx);
    }

    pub(super) fn back_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ui_button("response-back", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("arrow-left", icon::SM)).child("Back").on_click(cx.listener(|this, _, _, cx| {
            this.aside = None;
            cx.notify();
        }))
    }

    fn history_row(&self, history: &History, index: usize, entry: &LogDetail, cx: &mut Context<Self>) -> Div {
        let row = &entry.row;
        let status = row.status.map_or_else(|| row.outcome.clone(), |s| s.to_string());
        let facts = format!(
            "{} · {} · {} ms · {}{}{}",
            time_ago(row.at_ms),
            row.caller,
            row.duration_ms,
            fmt_size(row.response_bytes as usize),
            row.environment.as_ref().map(|e| format!(" · {e}")).unwrap_or_default(),
            if row.project.is_none() { format!(" · {}", crate::monitor_view::NO_PROJECT) } else { String::new() }
        );
        h_flex()
            .items_center()
            .gap(space::MD)
            .py(space::XXS)
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::XS)
                    .child(toggle_button(("history-old", index), "Old", history.old == index, cx).on_click(cx.listener(move |this, _, _, cx| this.pick(index, false, cx))))
                    .child(toggle_button(("history-new", index), "New", history.new == index, cx).on_click(cx.listener(move |this, _, _, cx| this.pick(index, true, cx)))),
            )
            .child(ui_badge(status, if row.outcome == "cancelled" { Tone::Neutral } else { status_tone(row.status.unwrap_or(0)) }, cx))
            .child(note(facts, cx))
    }

    pub(super) fn render_history(&self, history: &History, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let title = h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .child(self.back_button(cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Response history"))
            .child(note("from log, secrets masked", cx));
        let root = v_flex().size_full().gap(space::SM).child(title);
        let entries = match &history.entries {
            None => return root.child(note("Loading…", cx)),
            Some(Err(error)) => return root.child(div().text_color(tk.danger).child(error.clone())),
            Some(Ok(entries)) if entries.is_empty() => return root.child(note("This request has no logged response yet.", cx)),
            Some(Ok(entries)) => entries,
        };
        let rows: Vec<_> = entries.iter().enumerate().map(|(i, entry)| self.history_row(history, i, entry, cx)).collect();
        let stats = diff_stats(&history.diff);
        let truncated = entries.get(history.old).into_iter().chain(entries.get(history.new)).any(|e| e.row.body_truncated);
        let mut summary = if stats.added + stats.removed == 0 { "No difference".to_string() } else { format!("+{} added, -{} removed", stats.added, stats.removed) };
        if truncated {
            summary.push_str(" · a body was cut at 256 KB");
        }
        root.child(v_flex().id("history-rows").flex_none().max_h(px(110.)).overflow_y_scroll().children(rows))
            .child(note(summary, cx))
            .child(div().flex_1().min_h_0().rounded(px(radius::MD)).border_1().border_color(tk.border).overflow_hidden().child(diff_list(history.diff.len(), cx)))
    }
}
