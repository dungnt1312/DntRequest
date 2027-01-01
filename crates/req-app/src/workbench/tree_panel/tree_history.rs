//! The History view of the left panel (recent sends, read from the request log) and the method
//! colours. A click opens the saved request, or a draft rebuilt from the log entry.

use super::{TreeEvent, TreePanel};
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_layout::time_ago;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::project_ref::ProjectKey;
use req_core::request_from_log::doc_from_log;
use req_core::request_log_filter::LogFilter;

const ENTRIES: u32 = 200;

/// Colour of a method label, the way API clients usually paint them.
pub(crate) fn method_color(method: &str, cx: &App) -> Hsla {
    let tk = tokens(cx);
    match method {
        "GET" => tk.success,
        "POST" => tk.warning,
        "PUT" | "PATCH" => tk.method_put,
        "DELETE" => tk.danger,
        _ => tk.text_secondary,
    }
}

impl TreePanel {
    /// Re-reads the list off the UI thread. Scheduled runs are left out: they would flood it.
    pub fn reload_history(&mut self, cx: &mut Context<Self>) {
        let log = crate::request_log_service::handle(cx);
        let of_project = self.workspace.as_ref().map(|ws| LogFilter::of_user(ProjectKey::of(ws))).unwrap_or_default();
        let task = cx.background_spawn(async move {
            let filter = LogFilter { callers: ["user", "chat", "mcp"].map(String::from).to_vec(), ..of_project };
            log.log().and_then(|log| log.query(&filter, ENTRIES, 0).ok()).unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let rows = task.await;
            this.update(cx, |this, cx| {
                this.history = rows;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn open_history(&mut self, id: i64, item_path: Option<String>, cx: &mut Context<Self>) {
        let saved = item_path.and_then(|p| ItemPath::parse(&p).ok()).filter(|p| self.workspace.as_ref().is_some_and(|ws| ws.exists(p)));
        if let Some(path) = saved {
            return cx.emit(TreeEvent::OpenRequest(path));
        }
        let log = crate::request_log_service::handle(cx);
        let task = cx.background_spawn(async move { log.log().and_then(|log| log.detail(id).ok().flatten()) });
        cx.spawn(async move |this, cx| {
            let detail = task.await;
            this.update(cx, |_, cx| match detail {
                Some(detail) => cx.emit(TreeEvent::OpenDraft(doc_from_log(&detail))),
                None => ui_toast::show(Toast::error("This entry is no longer in the log."), cx),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let rows: Vec<AnyElement> = self
            .history
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let (id, item_path) = (entry.id, entry.item_path.clone());
                let status = match (entry.status, &entry.error) {
                    (Some(code), _) => code.to_string(),
                    (None, Some(_)) => "error".to_string(),
                    _ => "—".to_string(),
                };
                let ok = entry.status.is_some_and(|c| c < 400);
                v_flex()
                    .id(("history-row", index))
                    .flex_none()
                    .px(space::MD)
                    .py(space::XS)
                    .rounded(px(radius::MD))
                    .cursor_pointer()
                    .hover(|s| s.bg(tk.hover))
                    .child(
                        h_flex()
                            .gap(space::SM)
                            .child(div().flex_none().text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(method_color(&entry.method, cx)).child(entry.method.clone()))
                            .child(div().flex_1().min_w_0().truncate().child(entry.url.clone()))
                            .child(div().flex_none().text_size(px(text_size::micro())).text_color(if ok { tk.success } else { tk.danger }).child(status)),
                    )
                    .child(div().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(format!("{} · {} ms{}", time_ago(entry.at_ms), entry.duration_ms, if entry.project.is_none() { format!(" · {}", crate::monitor_view::NO_PROJECT) } else { String::new() })))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_history(id, item_path.clone(), cx)))
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty().then(|| div().p(space::LG).text_color(tk.text_secondary).text_size(px(text_size::caption())).child("No requests sent yet."));
        v_flex().id("history-scroll").flex_1().min_h_0().overflow_y_scroll().p(space::SM).gap(space::XXS).children(empty).children(rows).into_any_element()
    }
}
