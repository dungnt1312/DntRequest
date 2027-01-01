//! What the panel editor does: "Run" (a send as the user, keeping the masked response), "Save
//! panel", and opening the editor from the Dashboards tab.

use super::panel_editor::{EditorClosed, EditorStart, Loaded, PanelEditor, PanelKind};
use gpui_kit::*;
use req_core::caller_policy::Caller;
use req_core::dashboard_panel_store::{ChartKind, Panel, delete_panel, free_panel_name, name_from_title};
use req_core::item_path::ItemPath;
use req_core::schedule_runner::JobId;
use req_core::send_gateway::{SendContext, send_saved};
use req_core::value_panel_approvals::save_panel_of_user;

impl PanelEditor {
    pub(super) fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(request), false) = (self.request.clone(), self.running) else { return };
        let path = ItemPath::parse(&request);
        let doc = path.and_then(|path| Ok((self.workspace.read_request(&path)?, path)));
        let (doc, path) = match doc {
            Ok(found) => found,
            Err(err) => {
                self.response = Some(Err(format!("{err:#}")));
                return cx.notify();
            }
        };
        let mut context = SendContext::new(self.workspace.clone(), crate::send_question_queue::confirmer(cx, None));
        let (log, environment) = (self.log.clone(), self.environment.clone());
        let value = self.kind == PanelKind::Value;
        self.running = true;
        cx.notify();
        let task = cx.background_spawn(async move {
            context.log = log.log();
            let outcome = send_saved(&context, &path, &doc, environment.as_deref(), Caller::User);
            let record = outcome.record();
            match (&record.response_body, &record.error) {
                (Some(body), _) if value => Ok(Loaded { json: serde_json::from_str(body).ok(), headers: record.response_headers.clone(), at_ms: None }),
                (Some(body), _) => serde_json::from_str(body).map(|json| Loaded { json: Some(json), headers: Vec::new(), at_ms: None }).map_err(|e| format!("Status {}: the response is not JSON ({e})", record.status.unwrap_or_default())),
                (None, Some(error)) => Err(error.clone()),
                (None, None) => Err("The response has no text body.".to_string()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = task.await;
            this.update(cx, |this, cx| {
                this.running = false;
                // Another request may have been picked meanwhile.
                if this.request.as_deref() == Some(request.as_str()) {
                    this.response = Some(response);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_string();
        let value = self.kind == PanelKind::Value;
        let panel = Panel {
            title: title.clone(),
            request: self.request.clone().unwrap_or_default(),
            environment: self.environment.clone(),
            refresh_minutes: self.minutes.filter(|_| !value),
            rule: if value { Default::default() } else { self.rule(cx) },
            chart: if value { ChartKind::Line } else { self.chart },
            response_value: value.then(|| self.value_rule(cx)),
        };
        let saved = (|| {
            let collection = ItemPath::parse(&panel.request).map(|p| p.collection().to_string()).map_err(|_| anyhow::anyhow!("pick a saved request"))?;
            let id = match &self.editing {
                // Picking a request of another collection moves the panel there.
                Some(id) if id.collection == collection => id.clone(),
                _ => {
                    let name = name_from_title(&title);
                    anyhow::ensure!(!name.is_empty(), "the panel needs a title");
                    free_panel_name(&self.workspace, &collection, &name)?
                }
            };
            save_panel_of_user(&self.workspace, &id, &panel)?;
            if let Some(old) = self.editing.as_ref().filter(|old| **old != id) {
                delete_panel(&self.workspace, old)?;
            }
            anyhow::Ok(id)
        })();
        match saved {
            // It sends nothing: there is nothing to fetch or to approve.
            Ok(_) if value => cx.emit(EditorClosed::Saved),
            Ok(id) => {
                // Fetches with the new rule at once, or after the yes.
                crate::schedule_service::saved(self.workspace.clone(), JobId::Panel(id), cx);
                cx.emit(EditorClosed::Saved);
            }
            Err(err) => {
                self.error = Some(format!("{err:#}").into());
                cx.notify();
            }
        }
    }
}

impl super::DashboardView {
    pub(crate) fn chart_value(&mut self, request: String, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_editor(EditorStart::Value { request, path }, window, cx);
    }

    pub(super) fn open_editor(&mut self, start: EditorStart, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let log = self.log.clone();
        let editor = cx.new(|cx| PanelEditor::new(ws, log, start, window, cx));
        let sub = cx.subscribe(&editor, |this, _, _: &EditorClosed, cx| {
            this.editor = None;
            this.reload(cx);
            cx.notify();
        });
        self.editor = Some((editor, sub));
        cx.notify();
    }
}
