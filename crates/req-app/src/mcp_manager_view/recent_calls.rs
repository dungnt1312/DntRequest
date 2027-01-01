//! What outside agents did lately: tool calls of this run (in memory) and their sends from the
//! request log, whichever project they were for. Refreshed every two seconds while the section is on screen.

use super::McpManagerView;
use super::manager_widgets::{caption, titled_block};
use crate::design_tokens::{space, text_size, tokens};
use crate::mcp_runtime::McpRuntime;
use crate::monitor_view::start_of_today;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::agent_activity_log::ActivityFilter;
use req_core::mcp_call_log::CallOutcome;
use req_core::request_log_filter::LogFilter;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(2);
const SENDS_SHOWN: u32 = 10;

/// "14:03:09", local time.
fn clock(ms: u64) -> String {
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let t = time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).unwrap_or(time::OffsetDateTime::UNIX_EPOCH).to_offset(offset);
    format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())
}

impl McpManagerView {
    /// Started by drawing; ends once the manager has not been drawn for a few rounds.
    pub(super) fn poll(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.polling, true) {
            return;
        }
        let log = crate::request_log_service::handle(cx);
        cx.spawn(async move |this, cx| {
            loop {
                let log = log.clone();
                let (sends, today) = cx
                    .background_spawn(async move {
                        let filter = LogFilter { callers: vec!["mcp".into()], ..Default::default() };
                        let Some(log) = log.log() else { return Default::default() };
                        let today = ActivityFilter { from_ms: Some(start_of_today()), ..Default::default() };
                        (log.query(&filter, SENDS_SHOWN, 0).unwrap_or_default(), log.count_agent_activity(&today).ok())
                    })
                    .await;
                let shown = this.update(cx, |this, cx| {
                    (this.recent_sends, this.actions_today) = (sends, today);
                    let visible = this.drawn_at.elapsed() < EVERY * 3;
                    this.polling = visible;
                    if visible {
                        cx.notify();
                    }
                    visible
                });
                if !matches!(shown, Ok(true)) {
                    break;
                }
                cx.background_executor().timer(EVERY).await;
            }
        })
        .detach();
    }

    /// Tool calls, then sends.
    pub(super) fn recent_calls(&self, cx: &mut Context<Self>) -> [Div; 2] {
        let tk = tokens(cx);
        let row = |time: String, what: String, result: String, color: Hsla| {
            h_flex()
                .gap(space::MD)
                .text_size(px(text_size::caption()))
                .child(div().flex_none().text_color(tk.text_tertiary).child(time))
                .child(div().flex_1().min_w_0().truncate().child(what))
                .child(div().flex_none().text_color(color).child(result))
        };
        let calls: Vec<Div> = cx
            .global::<McpRuntime>()
            .calls
            .recent()
            .into_iter()
            .map(|call| {
                let (result, color) = match call.outcome {
                    CallOutcome::Ok => (format!("ok · {} ms", call.duration_ms), tk.success),
                    CallOutcome::Error => ("error".to_string(), tk.danger),
                    CallOutcome::Denied => ("denied".to_string(), tk.warning),
                };
                row(clock(call.at_ms), call.tool, result, color)
            })
            .collect();
        let sends: Vec<Div> = self
            .recent_sends
            .iter()
            .map(|send| {
                let result = send.status.map_or_else(|| send.outcome.clone(), |s| s.to_string());
                let color = match send.outcome.as_str() {
                    "ok" => tk.success,
                    "cancelled" => tk.text_secondary,
                    _ => tk.danger,
                };
                let project = send.project.as_ref().map(|project| format!("{} · ", crate::open_projects::label_of(project, cx))).unwrap_or_default();
                row(clock(send.at_ms), format!("{project}{} {}", send.method, send.url), result, color)
            })
            .collect();
        let list = |rows: Vec<Div>, none: &'static str| v_flex().w_full().gap(space::SM).when(rows.is_empty(), |d| d.child(caption(none, cx))).children(rows);
        [
            titled_block("Recent tool calls", None, list(calls, "No calls since the app started."), cx),
            titled_block("Recent sends by agents", None, list(sends, "Nothing in the request log."), cx),
        ]
    }
}
