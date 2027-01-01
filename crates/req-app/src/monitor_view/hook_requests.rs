//! Requests that the hooks of a send sent: rows of their own in the log, tied to the send. The drawer of the one leads to
//! the other.

use super::MonitorView;
use super::monitor_format::{duration, method_color, status_chip};
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::request_log_query::LogRow;
use req_core::request_log_store::RequestLog;

/// A few rows are seen at once; the others are scrolled to.
const LIST_H: f32 = 116.;

/// "sent by hook collection before of shop/orders"
pub(super) fn sent_by_text(row: &LogRow) -> Option<String> {
    row.sent_by_hook.as_ref().map(|hook| format!("sent by hook {hook}"))
}

/// The send a row belongs to, if a hook sent it, and the rows its own hooks sent.
#[derive(Default)]
pub(super) struct HookFamily {
    parent: Option<LogRow>,
    children: Vec<LogRow>,
}

impl HookFamily {
    /// What cannot be read is left out: the row itself is on screen.
    pub fn of(log: &RequestLog, row: &LogRow) -> Self {
        let parent = row.parent_send_id.as_deref().and_then(|id| log.parent_send(id).ok()?);
        let children = row.send_id.as_deref().and_then(|id| log.sent_by_hooks(id).ok()).unwrap_or_default();
        Self { parent, children }
    }
}

impl MonitorView {
    /// Opens the drawer of the send with this id.
    pub(crate) fn show_send(&mut self, send_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set_tab(super::MonitorTab::Overview, cx);
        let log = self.log.clone();
        let task = cx.background_spawn(async move {
            // It may still be waiting to be written.
            log.flush();
            log.log().and_then(|log| log.parent_send(&send_id).ok()?).map(|row| row.id)
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(id) = task.await else { return };
            this.update_in(cx, |this, window, cx| this.open_drawer(id, window, cx)).ok();
        })
        .detach();
    }

    fn render_relative(&self, row: &LogRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let id = row.id;
        let (status, color) = status_chip(row.status, &row.outcome, cx);
        h_flex()
            .id(("hook-relative", id as usize))
            .items_center()
            .gap(space::MD)
            .px(space::SM)
            .py(space::XXS)
            .rounded(px(radius::SM))
            .cursor_pointer()
            .hover(|s| s.bg(tk.hover))
            .child(div().flex_none().font_weight(FontWeight::BOLD).text_color(method_color(&row.method, cx)).child(row.method.clone()))
            .child(div().flex_1().min_w_0().truncate().child(row.item_path.clone().unwrap_or_else(|| row.url.clone())))
            .child(div().flex_none().text_color(color).child(status))
            .child(div().flex_none().text_color(tk.text_secondary).child(duration(row.duration_ms)))
            .on_click(cx.listener(move |this, _, window, cx| this.open_drawer(id, window, cx)))
    }

    pub(super) fn render_family(&self, family: &HookFamily, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (title, rows) = match (&family.parent, family.children.len()) {
            (Some(parent), _) => ("Sent by a hook of this request".to_string(), std::slice::from_ref(parent)),
            (None, 0) => return None,
            (None, count) => (format!("Sent by its hooks ({count})"), &family.children[..]),
        };
        let title = div().text_color(tokens(cx).text_secondary).child(title);
        let rows: Vec<_> = rows.iter().map(|row| self.render_relative(row, cx)).collect();
        Some(v_flex().id("drawer-hook-requests").flex_none().max_h(px(LIST_H)).overflow_y_scroll().text_size(px(text_size::caption())).child(title).children(rows))
    }
}
