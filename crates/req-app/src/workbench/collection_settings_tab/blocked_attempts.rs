//! "Blocked attempts": the last sends of this collection that the rules above stopped, with the reason.

use super::super::settings_page::{Col, caption, cell, mono, section, table_head, table_line};
use super::CollectionSettingsView;
use crate::design_tokens::{space, tokens};
use crate::monitor_view::caller_text;
use crate::ui::ui_layout::time_ago;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use std::time::Duration;

const SHOWN: u32 = 10;
const REFRESH: Duration = Duration::from_secs(2);
const REQUEST: Col = Col::Share(56.);
const FROM: Col = Col::Share(24.);
const WHEN: Col = Col::Share(20.);

impl CollectionSettingsView {
    /// Reads the blocked rows off the UI thread now and then while the tab is open.
    pub(super) fn watch_log(&mut self, cx: &mut Context<Self>) {
        let Some(log) = crate::request_log_service::handle(cx).log() else { return };
        cx.spawn(async move |this, cx| {
            loop {
                let Ok((project, collection)) = this.update(cx, |this, _| (ProjectKey::of(&this.workspace), this.collection.clone())) else { break };
                let filter = LogFilter { collection: Some(collection), outcomes: vec!["blocked".into(), "denied".into()], ..LogFilter::of_user(project) };
                let reader = log.clone();
                let rows = cx.background_spawn(async move { reader.query(&filter, SHOWN, 0) }).await;
                let alive = this.update(cx, |this, cx| {
                    if let Ok(rows) = rows
                        && this.blocked.as_ref() != Some(&rows)
                    {
                        this.blocked = Some(rows);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(REFRESH).await;
            }
        })
        .detach();
    }

    pub(super) fn render_blocked(&self, cx: &App) -> Option<Div> {
        let tk = tokens(cx);
        let blocked = self.blocked.as_ref()?;
        let block = section("Blocked attempts", "Requests stopped by the rules above.", cx);
        if blocked.is_empty() {
            return Some(block.child(caption("None.", tk.text_secondary)));
        }
        let rows = blocked.iter().map(|row| {
            let why = row.error.clone().unwrap_or_else(|| row.outcome.clone());
            let request = v_flex().py(space::SM).gap(space::XXS).child(mono(div(), cx).truncate().child(format!("{} {}", row.method, row.url))).child(caption(why, tk.danger));
            let muted = |col: Col, text: String| cell(col).truncate().text_color(tk.text_secondary).child(text);
            table_line(cx).child(cell(REQUEST).child(request)).child(muted(FROM, caller_text(&row.caller, None))).child(muted(WHEN, time_ago(row.at_ms)))
        });
        Some(block.child(v_flex().w_full().child(table_head(vec![("REQUEST".into(), REQUEST), ("FROM".into(), FROM), ("WHEN".into(), WHEN)], cx)).children(rows)))
    }
}
