//! "Send again" of the log drawer: the saved request when it still exists, else the request as it
//! was logged (secrets come back as `{{names}}` and are filled from the same environment). Always in the project of the
//! row: another one may have other servers and secrets under the same names.

use super::MonitorView;
use crate::open_projects;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::caller_policy::Caller;
use req_core::project_ref::ProjectKey;
use req_core::request_from_log::{doc_from_log, resend_problem};
use req_core::send_gateway::{SendContext, SendOutcome, send, send_saved};

/// Why a row cannot be sent again from here.
pub(super) fn resend_refusal(project: Option<&ProjectKey>, cx: &App) -> Option<String> {
    match project {
        None => Some("Can't be sent again: it is from before projects were recorded.".to_string()),
        Some(project) if open_projects::find(project, cx).is_none() => Some(format!("Open project {} to send it again.", open_projects::label_of(project, cx))),
        Some(_) => None,
    }
}

impl MonitorView {
    pub(super) fn send_again(&mut self, cx: &mut Context<Self>) {
        let Some(drawer) = &mut self.drawer else { return };
        let Some(Ok(detail)) = &drawer.detail else { return };
        let Some(ws) = detail.row.project.as_ref().and_then(|project| open_projects::find(project, cx)).map(|one| one.workspace) else { return };
        let saved = drawer.openable.clone();
        if saved.is_none()
            && let Some(problem) = resend_problem(detail)
        {
            drawer.note = Some(format!("Can't send this entry again: {problem}.").into());
            return cx.notify();
        }
        let (logged, row) = (doc_from_log(detail), detail.row.clone());
        drawer.note = Some("Sending…".into());
        cx.notify();
        let mut context = SendContext::new(ws.clone(), crate::send_question_queue::confirmer(cx, None));
        let log = self.log.clone();
        let task = cx.background_spawn(async move {
            context.log = log.log();
            let environment = row.environment.as_deref();
            let outcome = match &saved {
                Some(path) => match ws.read_request(path) {
                    Ok(doc) => send_saved(&context, path, &doc, environment, Caller::User),
                    Err(err) => return Err(format!("{err:#}")),
                },
                None => send(&context, &logged, row.collection.as_deref(), environment, Caller::User),
            };
            if let Some(log) = &context.log {
                log.flush();
            }
            match outcome {
                SendOutcome::Sent { record, .. } => Ok(record.status.unwrap_or_default()),
                SendOutcome::Blocked { reason, .. } | SendOutcome::Denied { reason, .. } => Err(reason),
                SendOutcome::Failed { error, .. } => Err(error),
            }
        });
        let id = drawer.id;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if let Some(drawer) = this.drawer.as_mut().filter(|d| d.id == id) {
                    drawer.note = None;
                }
                match result {
                    Ok(status) => ui_toast::show(Toast::success(format!("Sent again: {status}")), cx),
                    Err(error) => ui_toast::show(Toast::error(error), cx),
                }
                this.filters_changed(cx);
            })
            .ok();
        })
        .detach();
    }
}
