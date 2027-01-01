//! Runs panel refreshes and request checks while the app is open: one background thread with a
//! due time per job. The jobs are re-read from the workspace files when something changed. A job
//! the user approved runs at once, then every N minutes; any other waits (`needs_approval`).
//! Dropping the runner stops it.

use crate::request_log_store::RequestLog;
use crate::schedule_worker::Worker;
pub use crate::schedule_job::JobId;
use crate::send_gateway::ConfirmSend;
use crate::workspace_store::Workspace;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct RunnerTiming {
    /// Length of one "minute" (tests shorten it).
    pub minute: Duration,
    /// How often the files are looked at again, also for edits made outside the app.
    pub rescan: Duration,
}

impl Default for RunnerTiming {
    fn default() -> Self {
        Self { minute: Duration::from_secs(60), rescan: Duration::from_secs(20) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobState {
    pub running: bool,
    pub last_run_ms: Option<u64>,
    pub last_ok_ms: Option<u64>,
    pub last_status: Option<u16>,
    /// Why the last run failed; `None` after a good one.
    pub last_error: Option<String>,
    /// Why the job does not run by itself until the user approves it.
    pub needs_approval: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleEvent {
    pub job: JobId,
    /// The job failed now and had not failed on the run before.
    pub newly_failed: Option<String>,
}

/// How long a drop waits for a running job.
const STOP_WAIT: Duration = Duration::from_secs(2);

pub type OnScheduleEvent = Arc<dyn Fn(ScheduleEvent) + Send + Sync>;

pub(crate) enum Command {
    Workspace(Option<Workspace>),
    RunNow(JobId),
    Stop,
}

pub(crate) type SharedConfirm = Arc<Mutex<ConfirmSend>>;
pub(crate) type States = Arc<Mutex<HashMap<JobId, JobState>>>;

pub(crate) fn lock(states: &States) -> MutexGuard<'_, HashMap<JobId, JobState>> {
    states.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct ScheduleRunner {
    commands: Sender<Command>,
    states: States,
    stopping: Arc<AtomicBool>,
    confirm: SharedConfirm,
    thread: Option<JoinHandle<()>>,
}

impl ScheduleRunner {
    pub fn start(log: Arc<RequestLog>, timing: RunnerTiming, on_event: OnScheduleEvent) -> std::io::Result<Self> {
        let (commands, received) = channel();
        let states = States::default();
        let stopping = Arc::new(AtomicBool::new(false));
        let confirm: SharedConfirm = Arc::new(Mutex::new(Arc::new(|_| false)));
        let worker = Worker { log, timing, on_event, states: states.clone(), stopping: stopping.clone(), confirm: confirm.clone(), workspace: None, jobs: HashMap::new() };
        let thread = std::thread::Builder::new().name("schedule-runner".into()).spawn(move || worker.run(received))?;
        Ok(Self { commands, states, stopping, confirm, thread: Some(thread) })
    }

    /// Who asks the user when "Run now" needs a yes (without it the answer is no).
    pub fn set_confirm(&self, confirm: ConfirmSend) {
        *self.confirm.lock().unwrap_or_else(PoisonError::into_inner) = confirm;
    }

    /// Whose panels and checks to run; `None` pauses.
    pub fn set_workspace(&self, workspace: Option<Workspace>) {
        // A stopped thread has nothing to tell.
        let _ = self.commands.send(Command::Workspace(workspace));
    }

    /// Runs the job once, as the user, as soon as the thread is free; its interval counts from then.
    pub fn run_now(&self, job: JobId) {
        let _ = self.commands.send(Command::RunNow(job));
    }

    pub fn states(&self) -> HashMap<JobId, JobState> {
        lock(&self.states).clone()
    }

    /// Checks whose last run failed and that are not waiting for an approval.
    pub fn failing_checks(&self) -> usize {
        lock(&self.states).iter().filter(|(job, state)| matches!(job, JobId::Check(_)) && state.last_error.is_some() && state.needs_approval.is_none()).count()
    }
}

impl ScheduleRunner {
    /// Starts nothing more. Does not wait for a job that is running; dropping it does, for a moment.
    pub(crate) fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.commands.send(Command::Stop);
    }
}

impl Drop for ScheduleRunner {
    fn drop(&mut self) {
        self.stop();
        let Some(thread) = self.thread.take() else { return };
        // A request in flight may take its whole timeout: quitting waits only a moment for it.
        let give_up = Instant::now() + STOP_WAIT;
        while !thread.is_finished() && Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(5));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}
