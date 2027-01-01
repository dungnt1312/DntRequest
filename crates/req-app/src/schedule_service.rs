//! The schedule runners of the open projects as a GPUI global: started once the request log is open, one per project
//! (`open_projects::sync` says which), and reporting back to the UI thread. A check that starts failing raises a toast;
//! `ScheduleStatus` changes after every run so views can redraw. Every call names the project it is about: which panel
//! has the focus changes nothing here.

use crate::open_projects;
use crate::request_log_service::LogHandle;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::project_ref::ProjectRef;
use req_core::schedule_project_runners::ProjectRunners;
use req_core::schedule_runner::{JobId, JobState, RunnerTiming, ScheduleEvent};
use req_core::schedule_saved_job::{Approval, approve_job, start_saved_job};
use req_core::send_gateway::ConfirmSend;
use req_core::workspace_store::Workspace;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

#[derive(Default)]
struct Shared {
    runners: OnceLock<ProjectRunners>,
    open: Mutex<Vec<Workspace>>,
}

impl Shared {
    fn failing_checks(&self) -> usize {
        self.runners.get().map_or(0, ProjectRunners::failing_checks)
    }
}

/// Observe it to hear about finished runs.
#[derive(Default)]
pub struct ScheduleStatus {
    /// Of all open projects.
    pub failing_checks: usize,
}

struct ScheduleGlobal {
    shared: Arc<Shared>,
    status: Entity<ScheduleStatus>,
}

impl Global for ScheduleGlobal {}

/// Call after `request_log_service::init` and `send_question_queue::init`.
pub fn init(cx: &mut App) {
    let shared = Arc::new(Shared::default());
    let status = cx.new(|_| ScheduleStatus::default());
    let (events, received) = async_channel::unbounded::<(ProjectRef, ScheduleEvent)>();
    let (starting, log) = (shared.clone(), crate::request_log_service::handle(cx));
    let confirm = crate::send_question_queue::confirmer(cx, None);
    let spawned = std::thread::Builder::new().name("schedule-start".into()).spawn(move || start(&starting, &log, confirm, events));
    if let Err(err) = spawned {
        req_core::error_log::note_error("couldn't start the scheduler", &err);
    }
    let (weak, runners) = (status.downgrade(), shared.clone());
    cx.spawn(async move |cx| {
        while let Ok((project, event)) = received.recv().await {
            let failing = runners.failing_checks();
            let alive = weak.update(cx, |status, cx| {
                status.failing_checks = failing;
                cx.notify();
            });
            if alive.is_err() {
                break;
            }
            if let (JobId::Check(request), Some(why)) = (&event.job, &event.newly_failed) {
                cx.update(|cx| {
                    // It ended after its project was left.
                    if open_projects::find(&project.key(), cx).is_none() {
                        return;
                    }
                    let place = open_projects::label_if_several(&project.key(), cx).map(|label| format!(" in {label}")).unwrap_or_default();
                    ui_toast::show(Toast::error(format!("Check failed{place}: {request}: {why}")), cx);
                });
            }
        }
    })
    .detach();
    cx.set_global(ScheduleGlobal { shared, status });
}

fn start(shared: &Shared, log: &LogHandle, confirm: ConfirmSend, events: async_channel::Sender<(ProjectRef, ScheduleEvent)>) {
    let Some(log) = log.log() else { return };
    let on_event = Arc::new(move |project, event| {
        // Nobody listens once the app is closing.
        let _ = events.try_send((project, event));
    });
    let runners = ProjectRunners::new(log, RunnerTiming::default(), confirm, on_event);
    // The lock is held so a project opened or closed meanwhile is not lost.
    let open = shared.open.lock().unwrap_or_else(PoisonError::into_inner);
    if let Err(err) = runners.sync(&open) {
        req_core::error_log::note_error("couldn't start the schedules of a project", &err);
    }
    let _ = shared.runners.set(runners);
}

/// The projects that are open from now on, each once. Those that were open already are left alone.
pub(crate) fn sync(open: Vec<Workspace>, cx: &mut App) {
    let global = cx.global::<ScheduleGlobal>();
    let (shared, status) = (global.shared.clone(), global.status.clone());
    let mut kept = shared.open.lock().unwrap_or_else(PoisonError::into_inner);
    *kept = open;
    if let Some(Err(err)) = shared.runners.get().map(|runners| runners.sync(&kept)) {
        ui_toast::show(Toast::error(format!("Schedules cannot run: {err}")), cx);
    }
    drop(kept);
    // The checks of a project that was left count no longer.
    status.update(cx, |status, cx| {
        status.failing_checks = shared.failing_checks();
        cx.notify();
    });
}

/// Sends the job's request once, as the user: for a click of the user only.
pub fn run_now(ws: &Workspace, job: JobId, cx: &App) {
    if let Some(runners) = cx.global::<ScheduleGlobal>().shared.runners.get() {
        runners.run_now(ws, job);
    }
}

/// Shows the user what the job would send again and again; a yes lets it run by itself. For a click
/// of the user only. A job approved as it is asks nothing.
pub fn approve(ws: Workspace, job: JobId, cx: &mut App) {
    let ask = crate::send_question_queue::confirmer(cx, None);
    // A schedule shows its state where the button is; a command line run is only seen in a terminal.
    let command_line = matches!(job, JobId::CommandLine { .. });
    let task = cx.background_spawn(async move { approve_job(&ws, &job, &ask) });
    cx.spawn(async move |cx| {
        let toast = match task.await {
            Ok(Approval::AlreadyGiven) if command_line => Toast::success("The command line may already run this as it is now."),
            Ok(Approval::Given) if command_line => Toast::success("Approved: the command line may run this until something in it changes."),
            Ok(_) => return,
            Err(err) => Toast::error(format!("{} is not approved: {err:#}", if command_line { "The command line run" } else { "The schedule" })),
        };
        cx.update(|cx| ui_toast::show(toast, cx));
    })
    .detach();
}

/// Call when the user saved a check or a panel: with an interval it asks and sends nothing before the yes.
pub fn saved(ws: Workspace, job: JobId, cx: &mut App) {
    let shared = cx.global::<ScheduleGlobal>().shared.clone();
    let ask = crate::send_question_queue::confirmer(cx, None);
    let project = ws.clone();
    let run_now = move |job| {
        if let Some(runners) = shared.runners.get() {
            runners.run_now(&project, job);
        }
    };
    let task = cx.background_spawn(async move { start_saved_job(&ws, job, &ask, run_now) });
    cx.spawn(async move |cx| {
        if let Err(err) = task.await {
            cx.update(|cx| ui_toast::show(Toast::error(format!("The schedule is not approved: {err:#}")), cx));
        }
    })
    .detach();
}

/// Empty when the project is not open.
pub fn states(ws: &Workspace, cx: &App) -> HashMap<JobId, JobState> {
    cx.global::<ScheduleGlobal>().shared.runners.get().map(|runners| runners.states(ws)).unwrap_or_default()
}

pub fn status(cx: &App) -> Entity<ScheduleStatus> {
    cx.global::<ScheduleGlobal>().status.clone()
}
