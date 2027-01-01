//! The thread of the schedule runner: keeps a due time per job, re-reads the jobs from the
//! workspace files and runs them one at a time.

use crate::dashboard_panel_store::list_panels;
use crate::item_path::ItemPath;
use crate::request_log_store::RequestLog;
use crate::schedule_approvals::approval_needed;
use crate::schedule_job::{JobId, RunBy, run_job};
use crate::schedule_runner::{Command, OnScheduleEvent, RunnerTiming, ScheduleEvent, SharedConfirm, States, lock};
use crate::scheduled_check_store::{find_check, list_checks};
use crate::workspace_store::{Workspace, change_counter};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

pub(crate) struct Due {
    /// `None` = manual only.
    every: Option<Duration>,
    at: Option<Instant>,
}

pub(crate) struct Worker {
    pub log: Arc<RequestLog>,
    pub timing: RunnerTiming,
    pub on_event: OnScheduleEvent,
    pub states: States,
    pub stopping: Arc<AtomicBool>,
    pub confirm: SharedConfirm,
    pub workspace: Option<Workspace>,
    pub jobs: HashMap<JobId, Due>,
}

/// Whether `job` is a check that somebody deleted since the jobs were read.
fn is_deleted_check(ws: &Workspace, job: &JobId) -> bool {
    matches!(job, JobId::Check(request) if ItemPath::parse(request).is_ok_and(|path| find_check(ws, &path).is_none()))
}

impl Worker {
    pub fn run(mut self, commands: Receiver<Command>) {
        let (mut seen, mut scanned) = (0, None::<Instant>);
        while !self.stopping.load(Ordering::SeqCst) {
            let changes = change_counter();
            if seen != changes || scanned.is_none_or(|at| at.elapsed() >= self.timing.rescan) {
                (seen, scanned) = (changes, Some(Instant::now()));
                self.scan();
            }
            let now = Instant::now();
            let next = self.jobs.iter().filter_map(|(job, due)| Some((due.at?, job.clone()))).min();
            let wait = match &next {
                Some((at, _)) => at.saturating_duration_since(now),
                None => self.timing.rescan,
            };
            // Short, so a change made through the app is picked up soon.
            match commands.recv_timeout(wait.min(Duration::from_millis(500))) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Command::Workspace(workspace)) => {
                    if workspace.as_ref().map(Workspace::root) != self.workspace.as_ref().map(Workspace::root) {
                        self.jobs.clear();
                        lock(&self.states).clear();
                        scanned = None;
                    }
                    self.workspace = workspace;
                }
                Ok(Command::RunNow(job)) => {
                    // The job may have been saved a moment ago.
                    self.scan();
                    // The interval counts from this run, so a new job does not run twice in a row.
                    if let Some(due) = self.jobs.get_mut(&job).filter(|due| due.at.is_some()) {
                        due.at = due.every.map(|every| Instant::now() + every);
                    }
                    let confirm = self.confirm.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    self.execute(job, RunBy::User(confirm));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Some((at, job)) = next
                        && at <= Instant::now()
                    {
                        if let Some(due) = self.jobs.get_mut(&job) {
                            due.at = due.every.map(|every| Instant::now() + every);
                        }
                        self.execute(job, RunBy::Schedule);
                    }
                }
            }
        }
    }

    fn scan(&mut self) {
        let Some(ws) = &self.workspace else { return };
        let mut wanted: HashMap<JobId, Option<u32>> = HashMap::new();
        // An unreadable workspace keeps the jobs as they were.
        let (Ok(panels), Ok(checks)) = (list_panels(ws), list_checks(ws)) else { return };
        wanted.extend(panels.into_iter().filter_map(|(id, panel)| Some((JobId::Panel(id), panel.ok()?.refresh_minutes))));
        wanted.extend(checks.into_iter().map(|c| (JobId::Check(c.request), Some(c.every_minutes))));
        self.jobs.retain(|job, _| wanted.contains_key(job));
        lock(&self.states).retain(|job, _| wanted.contains_key(job));
        let mut changed = Vec::new();
        for (job, minutes) in wanted {
            let every = minutes.map(|m| self.timing.minute.saturating_mul(m));
            let pause = every.and_then(|_| approval_needed(ws, &job));
            let at = match self.jobs.get(&job) {
                _ if pause.is_some() || every.is_none() => None,
                Some(due) if due.every == every && due.at.is_some() => due.at,
                Some(due) if due.at.is_some() => every.map(|e| Instant::now() + e),
                // New, or approved just now.
                _ => Some(Instant::now()),
            };
            self.jobs.insert(job.clone(), Due { every, at });
            if self.set_pause(&job, pause) {
                changed.push(job);
            }
        }
        for job in changed {
            (self.on_event)(ScheduleEvent { job, newly_failed: None });
        }
    }

    /// Whether that was news.
    fn set_pause(&self, job: &JobId, pause: Option<String>) -> bool {
        let mut states = lock(&self.states);
        if pause.is_none() && !states.contains_key(job) {
            return false;
        }
        let state = states.entry(job.clone()).or_default();
        let news = state.needs_approval != pause;
        state.needs_approval = pause;
        news
    }

    fn execute(&mut self, job: JobId, by: RunBy) {
        let Some(ws) = self.workspace.clone() else { return };
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        let had_failed = {
            let mut states = lock(&self.states);
            let state = states.entry(job.clone()).or_default();
            state.running = true;
            state.last_error.is_some()
        };
        (self.on_event)(ScheduleEvent { job: job.clone(), newly_failed: None });
        let result = run_job(&ws, &self.log, &job, &by);
        if is_deleted_check(&ws, &job) {
            // Nobody waits for its result any more, so it has not failed either.
            self.jobs.remove(&job);
            lock(&self.states).remove(&job);
            (self.on_event)(ScheduleEvent { job, newly_failed: None });
            return;
        }
        let run = match result {
            Ok(run) => run,
            Err(reason) => {
                if let Some(due) = self.jobs.get_mut(&job) {
                    due.at = None;
                }
                self.set_pause(&job, Some(reason));
                if let Some(state) = lock(&self.states).get_mut(&job) {
                    state.running = false;
                }
                (self.on_event)(ScheduleEvent { job, newly_failed: None });
                return;
            }
        };
        let now = crate::app_paths::now_ms();
        let newly_failed = run.error.clone().filter(|_| !had_failed);
        {
            let mut states = lock(&self.states);
            let state = states.entry(job.clone()).or_default();
            state.running = false;
            state.last_run_ms = Some(now);
            state.last_status = run.status;
            if run.error.is_none() {
                state.last_ok_ms = Some(now);
            }
            state.last_error = run.error;
        }
        (self.on_event)(ScheduleEvent { job, newly_failed });
    }
}
