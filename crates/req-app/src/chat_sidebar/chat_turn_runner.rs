//! Running chat turns: send the typed question (+ screenshots, mentions, last response), run
//! `run_chat_turn` on the background executor, stream its events into the panel, and stop / reset.

use super::{ChatEntry, ChatSidebar, PanelView};
use gpui_kit::*;
use req_core::api_tool_registry::ToolContext;
use req_core::chat_write_session::ChatWriteSession;
use req_core::llm_chat_agent_loop::{ToolRunner, TurnEvent, run_chat_turn};
use req_core::mcp_action_question::{ActionQuestion, ConfirmAction};
use req_core::workspace_store::Workspace;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Streamed text is drawn in batches, so a long answer is not re-laid out for every token.
const FRAME: Duration = Duration::from_millis(33);

impl ChatSidebar {
    /// "Stop": the running turn stops within a moment.
    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.cancel {
            flag.store(true, Ordering::Relaxed);
        }
        // A turn waiting on a delete question gets "no" and then sees the cancel flag.
        if let Some((_, reply)) = self.pending_delete.take() {
            let _ = reply.send(false);
        }
        cx.notify();
    }

    pub(crate) fn new_conversation(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        // Changes still waiting are dropped with their conversation: nothing was written.
        self.discard_waiting_on_leave();
        self.conversation.restart();
        self.picker = None;
        self.busy = false;
        self.cancel = None;
        self.view = PanelView::Chat;
        self.forget_composer_projects(cx);
        self.follow_focused_panel(cx);
        cx.notify();
    }

    /// Sends the typed text (+ attachments) and clears the input.
    pub(crate) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if self.submit(text, cx) {
            self.picker = None;
            self.input.update(cx, |state, cx| state.set_value("", window, cx));
            self.typed_in.forget();
        }
    }

    /// The tools of the next turn, which hides the secrets of `projects`, and the context of its project. Both stay as they are for the whole turn, whatever
    /// the panel shows meanwhile.
    fn turn_tools(&mut self, projects: Vec<Workspace>, cancel: &Arc<AtomicBool>, cx: &mut Context<Self>) -> (super::chat_tool_runner::ChatToolRunner, Option<ToolContext>) {
        let conversation = self.conversation.number;
        // Delete requests of this turn: the tool thread sends the question here and waits for the answer.
        let (confirm_tx, confirm_rx) = async_channel::unbounded::<Option<(ActionQuestion, std::sync::mpsc::Sender<bool>)>>();
        let confirm = crate::send_question_queue::action_confirmer(cx, Some(cancel.clone()));
        let confirm_other = confirm.clone();
        let confirm_delete: ConfirmAction = Arc::new(move |question| {
            // The panel has words for deleting only.
            if !question.deletes {
                return confirm_other(question);
            }
            let (reply_tx, reply_rx) = std::sync::mpsc::channel();
            if confirm_tx.send_blocking(Some((question.clone(), reply_tx))).is_err() {
                return false;
            }
            // No answer within two minutes (or the turn was stopped) counts as "no"; `None`
            // then takes the question off the panel, so a late click cannot look like a yes.
            let answer = reply_rx.recv_timeout(Duration::from_secs(120));
            if answer == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                req_core::agent_call_trail::note_timed_out();
            }
            if answer.is_err() {
                let _ = confirm_tx.send_blocking(None);
            }
            answer.unwrap_or(false)
        });
        cx.spawn(async move |this, cx| {
            while let Ok(request) = confirm_rx.recv().await {
                let shown = this.update(cx, |chat, cx| {
                    if chat.conversation.number == conversation {
                        if request.is_some() {
                            cx.emit(super::NeedsAttention);
                        }
                        chat.pending_delete = request;
                        chat.scroll_to_bottom();
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
        let (workspace, environments, environment_note, open_request) = match &self.panel(cx) {
            Some(w) => {
                let w = w.read(cx);
                (w.workspace(), w.agent_environments(), w.environment_note(), w.active_request_path())
            }
            None => Default::default(),
        };
        let ctx = workspace.map(|workspace| ToolContext {
            workspace,
            environments,
            confirm_delete,
            caller: req_core::caller_policy::Caller::Chat,
            // "Stop" also answers a send question of this turn with "no".
            confirm_send: crate::send_question_queue::confirmer(cx, Some(cancel.clone())),
            log: crate::request_log_service::handle(cx).log(),
            // "Stop" ends a send on its way, and a run after it.
            cancel: Some(cancel.clone()),
            agent: Default::default(),
        });
        let review = self.preferences.review_changes;
        let tools = super::chat_tool_runner::ChatToolRunner {
            session: ctx.clone().map(|ctx| ChatWriteSession::new(ctx, review, self.conversation.journal.clone(), self.turn)),
            projects,
            hub: cx.global::<crate::mcp_runtime::McpRuntime>().hub.clone(),
            confirm,
            open_request,
            environment_note,
            project: self.project_label(cx),
            review,
        };
        (tools, ctx)
    }

    /// Starts one turn with `text` + the attachments in the background; false when nothing was sent.
    pub(crate) fn submit(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        if self.busy || (text.is_empty() && self.conversation.attachments.is_empty() && self.conversation.chips.is_empty()) {
            return false;
        }
        if !self.llm.is_configured() {
            cx.emit(super::chat_panel_render::OpenAiSettings);
            self.conversation.entries.push(ChatEntry::Error("AI is not set up: enter Base URL and Model in Settings > AI chat.".into()));
            cx.notify();
            return false;
        }
        // The question stays in the input.
        if let Err(err) = self.ensure_project_is_open(cx) {
            crate::ui::ui_toast::show(crate::ui::ui_toast::Toast::error(format!("{err:#}")), cx);
            return false;
        }
        self.turn += 1;
        let turn = self.turn;
        let cancel = Arc::new(AtomicBool::new(false));
        let projects = self.projects_to_hide(cx);
        let (tools, ctx) = self.turn_tools(projects.clone(), &cancel, cx);
        // What was attached is read now, masked, and becomes part of the question.
        let (question, text) = match self.question_to_send(&text, &projects, ctx.as_ref(), cx) {
            Ok(question) => question,
            Err(err) => {
                self.conversation.entries.push(ChatEntry::Error(format!("{err:#}")));
                cx.notify();
                return false;
            }
        };
        self.turn_place = Some(self.place_text(cx));
        self.conversation.ask(text, &question);
        self.tell_panels(cx);
        self.busy = true;
        self.cancel = Some(cancel.clone());
        self.scroll_to_bottom();
        cx.notify();

        let settings = self.llm.clone();
        let history = self.conversation.history.clone();
        let conversation = self.conversation.number;
        let (event_tx, event_rx) = async_channel::unbounded::<TurnEvent>();
        let task = cx.background_spawn(async move {
            let result = run_chat_turn(&settings, &tools, &history, &|event| { let _ = event_tx.send_blocking(event); }, &cancel);
            // Stored (and saved to disk) without secret values too, or not at all.
            result.and_then(|mut turn| {
                let mut body = json!({"messages": turn.new_messages});
                tools.redact(&mut body)?;
                turn.new_messages = body["messages"].as_array().cloned().unwrap_or_default();
                Ok(turn)
            })
        });
        cx.spawn(async move |this, cx| {
            let mut usage = (0, 0);
            // The sender is dropped when the turn ends, which ends this loop.
            while let Ok(first) = event_rx.recv().await {
                let mut batch = vec![first];
                batch.extend(std::iter::from_fn(|| event_rx.try_recv().ok()));
                let alive = this.update(cx, |chat, cx| {
                    if chat.conversation.number == conversation {
                        let follow = chat.at_bottom();
                        batch.drain(..).for_each(|event| chat.apply_turn_event(turn, event, &mut usage));
                        if follow {
                            chat.scroll_to_bottom();
                        }
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
                cx.background_executor().timer(FRAME).await;
            }
            let result = task.await;
            this.update(cx, |chat, cx| {
                if chat.conversation.number == conversation {
                    chat.finish_turn(turn, usage, result);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        true
    }

}

