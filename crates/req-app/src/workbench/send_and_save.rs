//! Sending and saving the active tab: Ctrl+Enter sends through the core gateway as the user, on
//! the background executor (the result of an older or cancelled send is dropped); Ctrl+S writes
//! the tab to its file (a draft first asks where: `save_request_dialog`).

use super::{ProjectItemChange, TableKind, Workbench, WorkbenchEvent};
use super::hook_pane::approve_typed;
use super::save_request_dialog::SaveKind;
use super::request_tab::{ResponseState, SendCancel};
use super::response_panel::{HooksOfSend, StreamPane};
use super::response_state::Arrived;
use crate::ui::ui_toast::{self, Toast};
use anyhow::Context as _;
use gpui_kit::*;
use req_core::approvals_inbox::host_to_allow;
use req_core::curl_paste::is_curl_command;
use req_core::event_stream_log::StreamWatch;
use req_core::hook_editor_state::HookTexts;
use req_core::item_path::ItemPath;
use req_core::request_model::RequestDoc;
use req_core::response_body_analysis::analyze_body;
use req_core::send_gateway::{SendContext, SendOutcome};
use req_core::sent_echo::{SentEcho, masked_request, send_for_user};
use req_core::trusted_collection_store::TrustedCollection;
use req_core::url_query_codec::split_url_query;
use req_core::value_panel_approvals::KeptPanels;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Whole-request timeout of a send from the editor.
const SEND_TIMEOUT: Duration = Duration::from_secs(120);

/// One gateway call; the log row is on disk when it returns, so History can show it.
fn send_and_log(context: &SendContext, doc: RequestDoc, path: Option<ItemPath>, environment: Option<String>) -> (SendOutcome, Option<SentEcho>) {
    let environment = environment.filter(|_| path.is_some());
    let (outcome, echo) = send_for_user(context, path.as_ref(), &doc, environment.as_deref());
    if let Some(log) = &context.log {
        log.flush();
    }
    (outcome, echo)
}

/// The response with everything its views need, prepared off the UI thread; other outcomes as is.
fn prepare(outcome: SendOutcome, echo: Option<SentEcho>) -> Result<Arrived, SendOutcome> {
    match outcome {
        SendOutcome::Sent { response, record } => {
            let body = analyze_body(&response).map(Arc::new).map_err(|e| e.to_string());
            Ok(Arrived { data: Arc::new(response), body, echo, record })
        }
        other => Err(other),
    }
}

impl Workbench {
    /// A query typed in the URL box moves into the params table, so the file's URL has no query.
    pub(crate) fn absorb_typed_query(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        let typed = tab.url.read(cx).value().to_string();
        // A cURL command that could not be read stays whole, for the user to correct.
        if !typed.contains('?') || is_curl_command(&typed) {
            return;
        }
        let (base, pairs) = split_url_query(typed.trim());
        let url = tab.url.clone();
        url.update(cx, |state, cx| state.set_value(base, window, cx));
        // Before the trailing empty row (in bulk mode the lines are added to the text).
        if self.tab(id).is_some_and(|tab| tab.params.is_bulk()) {
            self.append_bulk(id, TableKind::Params, &pairs, window, cx);
        } else {
            let at = self.tab(id).map_or(0, |tab| tab.params.rows.len().saturating_sub(1));
            self.insert_rows(id, TableKind::Params, at, &pairs, window, cx);
        }
    }

    pub fn save_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active {
            self.save_tab(id, window, cx);
        }
    }

    pub(crate) fn save_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.absorb_typed_query(id, window, cx);
        let Some(tab) = self.tab(id) else { return };
        let Some(path) = tab.path.clone() else {
            return self.open_save_dialog(id, SaveKind::New, window, cx);
        };
        match self.write_tab(id, &path, cx) {
            Ok(()) => ui_toast::show(Toast::success(format!("Saved {path}")), cx),
            Err(err) => ui_toast::show(Toast::error(format!("Couldn't save: {err:#}")), cx),
        }
    }

    /// Writes the tab to `path`; only then does the tab point at that file and count as saved.
    pub(crate) fn write_tab(&mut self, id: u64, path: &ItemPath, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let doc = self.tab(id).ok_or_else(|| anyhow::anyhow!("the tab is closed"))?.to_doc(cx);
        let ws = self.workspace.clone().ok_or_else(|| anyhow::anyhow!("the workspace folder isn't open"))?;
        // Saving confirms the captures but not those that wait, by what counts at this moment.
        self.refresh_waiting_captures(id);
        let panels = KeptPanels::of(&ws, path);
        ws.write_request(path, &doc)?;
        cx.emit(WorkbenchEvent::ProjectItems(ProjectItemChange::Written));
        let kept = panels.keep(&ws, Some(&doc));
        let mut hooks_kept = Ok(());
        if let Some(tab) = self.tab_mut(id) {
            let (pane, hooks) = (tab.hook_pane.clone(), HookTexts::of(&doc));
            hooks_kept = approve_typed(&ws, path, true, pane.read(cx).start(), &hooks);
            tab.now_saved_at(path, doc);
            pane.update(cx, |pane, cx| pane.saved_at(path, hooks, cx));
        }
        self.reload_lists(cx);
        self.schedule_draft_save(cx);
        hooks_kept.context("the request is saved, but its hooks wait for your review")?;
        self.confirm_own_captures(id).context("the request is saved, but its captures wait for your confirmation")?;
        kept.context("the request is saved, but its value panels wait for your confirmation")
    }

    pub fn send_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.start_active_run(cx) {
            return;
        }
        if let Some(id) = self.active {
            self.send_tab(id, window, cx);
        }
    }

    pub(crate) fn send_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.absorb_typed_query(id, window, cx);
        let Some(ws) = self.workspace.clone() else {
            return ui_toast::show(Toast::error("The workspace folder isn't open"), cx);
        };
        if self.tab(id).is_none_or(|tab| matches!(tab.response, ResponseState::Sending)) {
            return;
        }
        if !self.has_path_values(id, window, cx) {
            return;
        }
        self.take_hooks_of_file(id, window, cx);
        self.refresh_waiting_captures(id);
        let Some(tab) = self.tab(id) else { return };
        let doc = tab.to_doc(cx);
        // Of exactly the texts that are sent: a slot left out runs without a look at the approvals.
        let unconfirmed = tab.hook_pane.read(cx).unconfirmed(&HookTexts::of(&doc));
        let path = tab.path.clone();
        let waiting = tab.waiting.clone();
        let collection = tab.collection();
        let environment = collection.as_deref().and_then(|c| self.selected_environment(c));
        let cancel = Arc::new(AtomicBool::new(false));
        let mut context = SendContext::new(ws, crate::send_question_queue::confirmer(cx, Some(cancel.clone())));
        context.timeout = SEND_TIMEOUT;
        context.unconfirmed_captures = Some(waiting);
        context.unconfirmed_hooks = Some(unconfirmed);
        context.cancel = Some(cancel.clone());
        let watch = StreamWatch::new(doc.settings.stream);
        context.stream = Some(watch.clone());
        context.log = crate::request_log_service::handle(cx).log();
        let Some(tab) = self.tab_mut(id) else { return };
        tab.send_generation += 1;
        tab.sent_from = collection.clone();
        tab.sent_environment = environment.clone();
        let generation = tab.send_generation;
        tab.send_cancel = SendCancel(cancel);
        tab.unresolved.clear();
        tab.response = ResponseState::Sending;
        tab.response_panel.update(cx, |panel, cx| {
            panel.clear(cx);
            panel.stream = Some(StreamPane::new(watch));
        });
        self.follow_stream(id, generation, cx);
        cx.notify();
        let task = cx.background_spawn(async move {
            let (outcome, echo) = send_and_log(&context, doc, path, environment);
            let unresolved = outcome.record().unresolved.clone();
            (unresolved, prepare(outcome, echo))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (unresolved, result) = task.await;
            this.update_in(cx, |this, window, cx| {
                this.tree_panel.update(cx, |tree, cx| tree.reload_history(cx));
                this.show_outcome(id, generation, collection, unresolved, result, window, cx);
            })
            .ok();
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn show_outcome(&mut self, id: u64, generation: u64, collection: Option<String>, unresolved: Vec<String>, result: Result<Arrived, SendOutcome>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.send_generation == generation) else { return };
        tab.unresolved = unresolved;
        match result {
            Ok(arrived) => {
                tab.response = ResponseState::Done;
                let panel = tab.response_panel.clone();
                // Deferred: the panel reads the workbench, which is being updated here.
                window.defer(cx, move |window, cx| panel.update(cx, |panel, cx| panel.show(arrived, window, cx)));
            }
            Err(SendOutcome::Blocked { reason, add_host, record }) => {
                tab.response_panel.update(cx, |panel, cx| panel.show_hooks(HooksOfSend::of(&record), cx));
                // Offered only when adding it can change anything.
                let add_host = add_host.zip(collection).filter(|(pattern, collection)| {
                    let trusted = self.workspace.as_ref().and_then(|ws| TrustedCollection::open(ws, collection).ok());
                    !trusted.is_some_and(|t| t.allowed_hosts().contains(pattern))
                });
                tab.response = ResponseState::Blocked { reason, add_host };
            }
            Err(SendOutcome::Denied { reason, .. }) => tab.response = ResponseState::Denied(reason),
            Err(SendOutcome::Failed { error, record }) => {
                tab.response_panel.update(cx, |panel, cx| panel.show_hooks(HooksOfSend::of(&record), cx));
                tab.response = ResponseState::Failed { public: record.error.unwrap_or_else(|| error.clone()), error };
            }
            // `prepare` turns every answered send into `Ok`.
            Err(SendOutcome::Sent { .. }) => {}
        }
        self.refresh_hooks(id, cx);
        cx.notify();
    }

    /// The blocked state's button: asks whether to trust `host` for `collection`; after a yes, sends again.
    pub(crate) fn allow_host_and_resend(&mut self, id: u64, collection: &str, host: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let Some(generation) = self.tab(id).map(|tab| tab.send_generation) else { return };
        let (collection, host, allow) = (collection.to_string(), host.to_string(), crate::send_question_queue::host_allower(cx));
        let task = cx.background_spawn(async move { allow(&ws, &host_to_allow(&ws, &collection, &host)?) });
        cx.spawn_in(window, async move |this, cx| {
            let allowed = task.await;
            this.update_in(cx, |this, window, cx| match allowed {
                // Unless the tab has gone on to something else meanwhile.
                Ok(true) if this.tab(id).is_some_and(|tab| tab.send_generation == generation) => this.send_tab(id, window, cx),
                Ok(_) => {}
                Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
            })
            .ok();
        })
        .detach();
    }

    /// "Cancel": the transfer is aborted (dropping `SendCancel` sets the flag the sender watches),
    /// its result is ignored, and a question it is waiting on is answered "no". A stream that has
    /// begun ends normally instead: what arrived stays on screen and goes into the log.
    pub(crate) fn cancel_send(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(id).filter(|t| t.response_panel.read(cx).stream.as_ref().is_some_and(StreamPane::opened)) {
            tab.send_cancel.0.store(true, Ordering::Relaxed);
            return;
        }
        if let Some(tab) = self.tab_mut(id) {
            tab.send_generation += 1;
            tab.send_cancel = SendCancel::default();
            tab.response = ResponseState::Empty;
        }
        cx.notify();
    }

    /// Copies the active request as a one-line cURL command, secrets as `{{name}}`.
    pub(crate) fn copy_as_curl(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let Some(tab) = self.tab(id) else { return };
        let doc = tab.to_doc(cx);
        let path = tab.path.clone();
        let collection = tab.collection();
        let environment = collection.as_deref().and_then(|c| self.selected_environment(c));
        let context = SendContext::new(ws, Arc::new(|_| false));
        match masked_request(&context, collection.as_deref(), path.as_ref(), environment.as_deref(), &doc).and_then(|request| req_core::curl_command::to_curl(&request)) {
            Ok(curl) => {
                cx.write_to_clipboard(ClipboardItem::new_string(curl));
                ui_toast::show(Toast::success("cURL command copied, secrets as {{name}}"), cx);
            }
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
    }
}
