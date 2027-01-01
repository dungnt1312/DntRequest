//! The chosen result of a run: its tests, what it kept, and the answer as the request log stored it
//! (masked).

use super::{RunTabEvent, RunView};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use crate::workbench::response_panel::test_rows;
use gpui_kit::component::input::Editor;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_query::LogDetail;
use req_core::request_log_store::RequestLog;

/// What the log has for the chosen result; `None` = still reading.
pub(super) struct Detail(Option<Result<LogDetail, String>>);

fn read_detail(log: &RequestLog, project: ProjectKey, run: &str, path: &str, at_ms: u64) -> anyhow::Result<LogDetail> {
    let filter = LogFilter { project: Some(project), run_id: Some(run.to_string()), item_path: Some(path.to_string()), from_ms: Some(at_ms), to_ms: Some(at_ms), ..Default::default() };
    let row = log.query(&filter, 1, 0)?.into_iter().next().ok_or_else(|| anyhow::anyhow!("the request log has no entry for it"))?;
    log.detail(row.id)?.ok_or_else(|| anyhow::anyhow!("the request log has no entry for it"))
}

fn pretty(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body).ok().and_then(|value| serde_json::to_string_pretty(&value).ok()).unwrap_or_else(|| body.to_string())
}

impl RunView {
    pub(super) fn select_result(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.results.get(index) else { return };
        self.selected = Some(index);
        self.detail = Some(Detail(None));
        self.body.update(cx, |body, cx| body.set_value("", window, cx));
        cx.notify();
        let (path, at_ms, sent) = (result.path.clone(), result.at_ms, result.status.is_some());
        let Some(run) = self.run_id.clone().filter(|_| sent) else {
            self.detail = None;
            return;
        };
        let (log, generation, project) = (crate::request_log_service::handle(cx), self.generation, ProjectKey::of(&self.workspace));
        let task = cx.background_spawn(async move { 
            let log = log.open()?;
            // Its row may still be waiting to be written.
            log.flush();
            read_detail(&log, project, &run, &path, at_ms).map_err(|err| format!("{err:#}"))
         });
        cx.spawn_in(window, async move |this, cx| {
            let detail = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation || this.selected != Some(index) {
                    return;
                }
                let text = detail.as_ref().ok().and_then(|d| d.response_body.as_deref()).map(pretty).unwrap_or_default();
                this.body.update(cx, |body, cx| body.set_value(text, window, cx));
                this.detail = Some(Detail(Some(detail)));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_detail(&self, cx: &mut Context<Self>) -> Option<Div> {
        let tk = tokens(cx);
        let result = self.results.get(self.selected?)?;
        let caption = |text: String| div().flex_none().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let button = |id: &'static str, icon: &'static str, label: &'static str, cx: &mut Context<Self>| ui_button(id, ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon(icon, icon::SM)).child(label);
        let open = ItemPath::parse(&result.path).ok().map(|path| button("run-open-request", "external-link", "Open request", cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(RunTabEvent::OpenRequest(path.clone())))));
        let monitor = self.run_id.clone().map(|id| {
            button("run-in-monitor", "activity", "Show run in Monitor", cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(RunTabEvent::ShowInMonitor(id.clone()))))
        });
        let close = ui_icon_button("run-detail-close", "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(|this, _, _, cx| {
            (this.selected, this.detail) = (None, None);
            cx.notify();
        }));
        let head = h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(format!("{} {}", result.method, result.url)))
            .children(open)
            .children(monitor)
            .child(close);
        let answer = match &self.detail {
            None => None,
            Some(Detail(None)) => Some(caption("Loading…".into()).into_any_element()),
            Some(Detail(Some(Err(error)))) => Some(caption(format!("The answer cannot be shown: {error}")).into_any_element()),
            Some(Detail(Some(Ok(detail)))) if detail.response_body.is_none() => Some(caption("The body of the answer was not kept in the log.".into()).into_any_element()),
            Some(Detail(Some(Ok(_)))) => Some(div().flex_1().min_h(px(80.)).child(Editor::new(&self.body).disabled(true).size_full()).into_any_element()),
        };
        let rows = test_rows(&result.tests, &result.captures, cx);
        let tests = (!rows.is_empty()).then(|| v_flex().id("run-detail-tests").flex_none().max_h(px(130.)).overflow_y_scroll().children(rows));
        Some(
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap(space::MD)
                .p(space::LG)
                .rounded(px(radius::LG))
                .border_1()
                .border_color(tk.border)
                .child(head)
                .children(result.error.clone().map(|error| div().flex_none().text_color(tk.danger).child(error)))
                .children(result.note.clone().map(|note| div().flex_none().text_color(tk.warning).child(note)))
                .children(tests)
                .children(answer),
        )
    }
}
