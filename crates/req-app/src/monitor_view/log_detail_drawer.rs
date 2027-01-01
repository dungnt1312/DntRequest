//! The drawer on the right: one logged request and its response, as stored (masked), with
//! "Open request" and "Copy as cURL".

use super::hook_requests::{HookFamily, sent_by_text};
use super::monitor_format::{caller_text, duration, method_color, row_time, size, status_chip};
use super::send_again::resend_refusal;
use super::{MonitorEvent, MonitorPlace, MonitorView, NO_PROJECT};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::open_projects;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use crate::ui::ui_layout::{underline_tab, underline_tab_strip};
use gpui_kit::component::input::EditorState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::agent_activity_log::ActivityRow;
use req_core::curl_command::to_curl;
use req_core::http_request_sender::ResolvedRequest;
use req_core::item_path::ItemPath;
use req_core::request_log_query::LogDetail;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DrawerTab {
    Request,
    Response,
}

pub struct Drawer {
    pub id: i64,
    pub tab: DrawerTab,
    /// `None` while loading.
    pub detail: Option<Result<LogDetail, String>>,
    /// The saved request still exists, so it can be opened.
    pub openable: Option<ItemPath>,
    pub(super) request_body: Entity<EditorState>,
    pub(super) response_body: Entity<EditorState>,
    pub note: Option<SharedString>,
    /// The tool call that sent it.
    pub activity: Option<ActivityRow>,
    pub(super) family: HookFamily,
}

/// JSON bodies are indented; anything else is shown as stored.
fn pretty(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body).ok().and_then(|v| serde_json::to_string_pretty(&v).ok()).unwrap_or_else(|| body.to_string())
}

/// The logged request as a cURL command: the stored values, so secrets stay `{{names}}`.
pub fn curl_of(detail: &LogDetail) -> anyhow::Result<String> {
    to_curl(&ResolvedRequest {
        method: detail.row.method.clone(),
        url: detail.row.url.clone(),
        headers: detail.request_headers.clone(),
        body: detail.request_body.as_ref().map(|b| b.clone().into_bytes().into()),
        unresolved: Vec::new(),
        settings: Default::default(),
    })
}

impl MonitorView {
    pub(super) fn open_drawer(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let editor = |window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| EditorState::new(window, cx).language("json").line_number(true).soft_wrap(true).searchable(true));
        let tab = self.drawer.as_ref().map_or(DrawerTab::Request, |d| d.tab);
        self.drawer = Some(Drawer { id, tab, detail: None, openable: None, request_body: editor(window, cx), response_body: editor(window, cx), note: None, activity: None, family: HookFamily::default() });
        cx.notify();
        let log = self.log.clone();
        let open = open_projects::list(cx);
        let task = cx.background_spawn(async move {
            let detail = log.open().and_then(|log| match log.detail(id) {
                Ok(Some(detail)) => Ok(detail),
                Ok(None) => Err("This entry is no longer in the log.".to_string()),
                Err(err) => Err(format!("{err:#}")),
            });
            let path = detail.as_ref().ok().and_then(|d| ItemPath::parse(d.row.item_path.as_deref()?).ok());
            let project = detail.as_ref().ok().and_then(|d| d.row.project.as_ref());
            let workspace = project.and_then(|project| open.iter().find(|one| one.key() == *project)).map(|one| &one.workspace);
            let openable = path.filter(|p| workspace.is_some_and(|ws| ws.exists(p)));
            let bodies = detail.as_ref().ok().map(|d| (d.request_body.as_deref().map(pretty), d.response_body.as_deref().map(pretty)));
            let activity = detail.as_ref().ok().and_then(|d| log.log()?.activity_of_send(id, d.row.run_id.as_deref()).ok()?);
            let family = detail.as_ref().ok().and_then(|d| Some(HookFamily::of(&*log.log()?, &d.row))).unwrap_or_default();
            (detail, openable, bodies, activity, family)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (detail, openable, bodies, activity, family) = task.await;
            this.update_in(cx, |this, window, cx| {
                let Some(drawer) = this.drawer.as_mut().filter(|d| d.id == id) else { return };
                if let Some((request, response)) = bodies {
                    drawer.request_body.update(cx, |e, cx| e.set_value(request.unwrap_or_default(), window, cx));
                    drawer.response_body.update(cx, |e, cx| e.set_value(response.unwrap_or_default(), window, cx));
                }
                drawer.detail = Some(detail);
                (drawer.openable, drawer.activity, drawer.family) = (openable, activity, family);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn copy_curl(&mut self, cx: &mut Context<Self>) {
        let Some(drawer) = &mut self.drawer else { return };
        let Some(Ok(detail)) = &drawer.detail else { return };
        let curl = match curl_of(detail) {
            Ok(curl) => curl,
            Err(error) => {
                drawer.note = Some(format!("Not copied: {error:#}").into());
                return cx.notify();
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(curl));
        let missing = detail.request_body.is_none() && detail.row.request_bytes > 0;
        drawer.note = Some(if missing { "Copied without the body: it was not captured." } else { "cURL command copied" }.into());
        cx.notify();
    }

    pub(super) fn render_drawer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let drawer = self.drawer.as_ref()?;
        let tk = tokens(cx);
        let caption = px(text_size::caption());
        let close = ui_icon_button("drawer-close", "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(|this, _, _, cx| {
            this.drawer = None;
            cx.notify();
        }));
        let panel = v_flex()
            .id("log-drawer")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(relative(0.64))
            .min_w(px(340.))
            .max_w(px(620.))
            .gap(space::MD)
            .p(space::LG)
            .occlude()
            .border_l_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg();
        let panel = match &drawer.detail {
            None => panel.child(h_flex().justify_end().child(close)).child(div().text_color(tk.text_tertiary).child("Loading…")),
            Some(Err(error)) => panel.child(h_flex().justify_end().child(close)).child(div().text_color(tk.danger).child(error.clone())),
            Some(Ok(detail)) => {
                let row = &detail.row;
                let (status, color) = status_chip(row.status, &row.outcome, cx);
                let who = caller_text(&row.caller, row.caller_detail.as_deref());
                let mut facts = vec![row_time(row.at_ms, req_core::app_paths::now_ms()), who, duration(row.duration_ms), size(row.response_bytes)];
                facts.extend(row.environment.as_ref().map(|e| format!("environment {e}")));
                facts.push(row.project.as_ref().map_or_else(|| NO_PROJECT.to_string(), |project| format!("project {}", open_projects::label_of(project, cx))));
                let refusal = resend_refusal(row.project.as_ref(), cx);
                facts.extend((row.tests_passed + row.tests_failed > 0).then(|| format!("{} of {} tests passed", row.tests_passed, row.tests_passed + row.tests_failed)));
                facts.extend(sent_by_text(row));
                facts.extend(detail.retried.clone());
                facts.extend(row.hook_error.clone());
                let run = row.run_id.clone().map(|run| {
                    ui_button("drawer-run", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                        .child(button_icon("list", icon::SM))
                        .child("Whole run")
                        .on_click(cx.listener(move |this, _, _, cx| this.show_run(run.clone(), cx)))
                });
                let call = drawer.activity.clone().map(|row| {
                    ui_button("drawer-activity", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                        .child(button_icon("list", icon::SM))
                        .child("Agent activity")
                        .on_click(cx.listener(move |this, _, _, cx| this.show_activity_of(row.clone(), cx)))
                });
                let tab = |id: &'static str, label: &'static str, value: DrawerTab, cx: &mut Context<Self>| {
                    underline_tab(id, label, drawer.tab == value, cx).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(drawer) = &mut this.drawer {
                            drawer.tab = value;
                        }
                        cx.notify();
                    }))
                };
                let open = drawer.openable.clone().zip(row.project.clone()).map(|(path, project)| {
                    ui_button("drawer-open", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx)
                        .child(button_icon("external-link", icon::SM))
                        .child("Open request")
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(MonitorEvent::Open(project.clone(), MonitorPlace::Request(path.clone())))))
                });
                panel
                    .child(
                        h_flex()
                            .items_center()
                            .gap(space::MD)
                            .child(div().flex_none().font_weight(FontWeight::BOLD).text_color(method_color(&row.method, cx)).child(row.method.clone()))
                            .child(div().flex_none().px(space::MD).rounded_full().bg(tk.fill_secondary).text_color(color).text_size(caption).font_weight(FontWeight::SEMIBOLD).child(status))
                            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).children(row.item_path.clone()))
                            .child(close),
                    )
                    .child(div().id("drawer-url").flex_none().max_h(px(60.)).overflow_y_scroll().text_size(caption).child(row.url.clone()))
                    .child(div().flex_none().text_size(caption).text_color(tk.text_secondary).child(facts.join(" · ")))
                    .children(row.error.clone().map(|e| div().id("drawer-error").flex_none().max_h(px(54.)).overflow_y_scroll().text_size(caption).text_color(tk.danger).child(e)))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(space::MD)
                            .children(open)
                            .child(ui_button("drawer-resend", ButtonVariant::Secondary, ButtonSize::Sm, false, refusal.is_some(), cx).child(button_icon("send", icon::SM)).child("Send again").when(refusal.is_none(), |b| b.on_click(cx.listener(|this, _, _, cx| this.send_again(cx)))))
                            .child(ui_button("drawer-curl", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("copy", icon::SM)).child("Copy as cURL").on_click(cx.listener(|this, _, _, cx| this.copy_curl(cx))))
                            .children(run)
                            .children(call)
                            .children(refusal.map(|why| div().text_size(caption).text_color(tk.text_secondary).child(why)))
                            .children(drawer.note.clone().map(|n| div().text_size(caption).text_color(tk.text_secondary).child(n))),
                    )
                    .children(self.render_family(&drawer.family, cx))
                    .child(underline_tab_strip(cx).child(tab("drawer-tab-request", "Request", DrawerTab::Request, cx)).child(tab("drawer-tab-response", "Response", DrawerTab::Response, cx)))
                    .child(self.drawer_body(drawer, detail, cx))
            }
        };
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
#[path = "log_detail_drawer_tests.rs"]
mod tests;
