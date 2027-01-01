//! Starting, following and stopping a run. It works on its own thread for as long as it takes; what
//! happens arrives here through a channel.

use super::{RunView, Running};
use crate::ui::ui_toast::{self, Toast};
use crate::workbench::request_tab::SendCancel;
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use req_core::caller_policy::Caller;
use req_core::collection_runner::{RunEvent, RunOptions, plan_run, run_collection};
use req_core::item_path::ItemPath;
use req_core::run_report::{RunReport, RunResult, RunSummary, save_report};
use req_core::send_gateway::SendContext;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Per request, as for a send from the editor.
const SEND_TIMEOUT: Duration = Duration::from_secs(120);

enum Message {
    Started { id: String, total: usize },
    Sending(String),
    Done(Box<RunResult>),
    /// The report, and why it could not be stored.
    Ended(Result<(Box<RunReport>, Option<String>), String>),
}

/// Blocks until the run is over. The requests are read here, so what is sent is what is saved now.
fn work(context: &SendContext, folder: &ItemPath, order: &[String], options: &RunOptions, send: &async_channel::Sender<Message>) -> Result<(Box<RunReport>, Option<String>), String> {
    let text = |err| format!("{err:#}");
    let mut plan = plan_run(&context.workspace, folder).map_err(text)?;
    plan.sort_by_key(|planned| order.iter().position(|path| path == planned.path.as_str()).unwrap_or(usize::MAX));
    let report = run_collection(context, folder, &plan, options, Caller::User, |event| {
        let message = match event {
            RunEvent::Started { id, total } => Message::Started { id: id.to_string(), total },
            RunEvent::Sending { path, .. } => Message::Sending(path.as_str().to_string()),
            RunEvent::Done(result) => Message::Done(Box::new(result.clone())),
        };
        // The tab may be closed; its cancel flag then ends the run.
        let _ = send.send_blocking(message);
    })
    .map_err(text)?;
    if let Some(log) = &context.log {
        log.flush();
    }
    let unsaved = save_report(&context.workspace, &report).err().map(text);
    Ok((Box::new(report), unsaved))
}

impl RunView {
    fn options(&self, environment: Option<String>, only: BTreeSet<String>, cx: &App) -> Result<RunOptions, &'static str> {
        let number = |input: &Entity<InputState>| input.read(cx).value().trim().parse::<u32>().ok();
        Ok(RunOptions {
            environment,
            iterations: number(&self.iterations).ok_or("Iterations must be a whole number.")?,
            delay_ms: number(&self.delay).ok_or("The delay must be a whole number of milliseconds.")?.into(),
            stop_on_failure: self.stop_on_failure,
            use_environment_cookies: self.use_environment_cookies,
            only: Some(only),
            keep_existing_secrets: false,
        })
    }

    /// Sends the ticked requests, or those in `only`.
    pub(crate) fn start(&mut self, environment: Option<String>, only: Option<BTreeSet<String>>, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let only = only.unwrap_or_else(|| self.plan.iter().filter(|row| row.on).map(|row| row.path.clone()).collect());
        let options = match self.options(environment, only, cx) {
            Ok(options) => options,
            Err(problem) => {
                self.error = Some(problem.into());
                return cx.notify();
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let mut context = SendContext::new(self.workspace.clone(), crate::send_question_queue::confirmer(cx, Some(cancel.clone())));
        context.timeout = SEND_TIMEOUT;
        context.cancel = Some(cancel.clone());
        let log = crate::request_log_service::handle(cx);
        let (folder, order) = (self.folder.clone(), self.plan.iter().map(|row| row.path.clone()).collect::<Vec<_>>());
        let (send, messages) = async_channel::unbounded();
        let spawned = std::thread::Builder::new().name("collection-run".into()).spawn(move || {
            context.log = log.log();
            let ended = work(&context, &folder, &order, &options, &send);
            let _ = send.send_blocking(Message::Ended(ended));
        });
        if let Err(err) = spawned {
            self.error = Some(format!("Couldn't start the run: {err}").into());
            return cx.notify();
        }
        self.generation += 1;
        self.results.clear();
        self.summary = RunSummary::default();
        self.run_id = None;
        (self.report, self.error, self.selected, self.detail) = (None, None, None, None);
        self.running = Some(Running { cancel: SendCancel(cancel), total: 0, current: None });
        cx.notify();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            while let Ok(message) = messages.recv().await {
                let kept = this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.receive(message, cx);
                    }
                });
                if kept.is_err() {
                    return;
                }
            }
            // The thread ended without a word: it panicked.
            this.update(cx, |this, cx| {
                if this.generation == generation && this.running.take().is_some() {
                    this.error = Some("The run stopped unexpectedly.".into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn receive(&mut self, message: Message, cx: &mut Context<Self>) {
        match message {
            Message::Started { id, total } => {
                self.run_id = Some(id);
                self.running.iter_mut().for_each(|running| running.total = total);
            }
            Message::Sending(path) => self.running.iter_mut().for_each(|running| running.current = Some(path.clone())),
            Message::Done(result) => {
                self.summary.add(&result);
                self.results.push(*result);
                // Follows the run until the user looks at one result.
                if self.selected.is_none() {
                    self.scroll.scroll_to_item(self.results.len() - 1, ScrollStrategy::Bottom);
                }
            }
            Message::Ended(ended) => {
                self.running = None;
                match ended {
                    Ok((report, unsaved)) => {
                        self.report = Some(*report);
                        if let Some(problem) = unsaved {
                            ui_toast::show(Toast::error(problem), cx);
                        }
                    }
                    Err(error) => self.error = Some(error.into()),
                }
            }
        }
        cx.notify();
    }

    /// Ends the run after aborting the request on its way; its report still arrives.
    pub(super) fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = &self.running {
            running.cancel.0.store(true, std::sync::atomic::Ordering::SeqCst);
            cx.notify();
        }
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.running.as_ref().is_some_and(|running| running.cancel.0.load(std::sync::atomic::Ordering::SeqCst))
    }
}
