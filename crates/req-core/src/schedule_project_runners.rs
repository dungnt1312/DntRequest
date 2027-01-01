//! One schedule runner per open project. A project that is open keeps its runner whichever panel the user looks at and
//! however many show it: only opening and closing projects starts and stops anything (`sync`).

use crate::project_ref::{ProjectKey, ProjectRef};
use crate::request_log_store::RequestLog;
use crate::schedule_runner::{JobId, JobState, RunnerTiming, ScheduleEvent, ScheduleRunner};
use crate::send_gateway::ConfirmSend;
use crate::workspace_store::Workspace;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub type OnProjectEvent = Arc<dyn Fn(ProjectRef, ScheduleEvent) + Send + Sync>;

pub struct ProjectRunners {
    log: Arc<RequestLog>,
    timing: RunnerTiming,
    /// Who asks the user when "Run now" needs a yes.
    confirm: ConfirmSend,
    on_event: OnProjectEvent,
    runners: Mutex<HashMap<ProjectKey, ScheduleRunner>>,
}

impl ProjectRunners {
    pub fn new(log: Arc<RequestLog>, timing: RunnerTiming, confirm: ConfirmSend, on_event: OnProjectEvent) -> Self {
        Self { log, timing, confirm, on_event, runners: Mutex::default() }
    }

    fn runners(&self) -> MutexGuard<'_, HashMap<ProjectKey, ScheduleRunner>> {
        self.runners.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `open` = every project some panel shows, in any order, also more than once. Starts the runners that are missing
    /// and stops those whose project is gone. An error leaves the others running.
    pub fn sync(&self, open: &[Workspace]) -> std::io::Result<()> {
        let mut runners = self.runners();
        let wanted: Vec<ProjectKey> = open.iter().map(ProjectKey::of).collect();
        let gone: Vec<ScheduleRunner> = runners.extract_if(|key, _| !wanted.contains(key)).map(|(_, runner)| runner).collect();
        if !gone.is_empty() {
            gone.iter().for_each(ScheduleRunner::stop);
            // Waits for a request in flight, so not here.
            std::thread::Builder::new().name("schedule-stop".into()).spawn(move || drop(gone))?;
        }
        for (ws, key) in open.iter().zip(wanted) {
            if !runners.contains_key(&key) {
                runners.insert(key, self.start(ws)?);
            }
        }
        Ok(())
    }

    fn start(&self, ws: &Workspace) -> std::io::Result<ScheduleRunner> {
        let (project, on_event) = (ProjectRef::of(ws), self.on_event.clone());
        let runner = ScheduleRunner::start(self.log.clone(), self.timing, Arc::new(move |event| on_event(project.clone(), event)))?;
        runner.set_confirm(self.confirm.clone());
        runner.set_workspace(Some(ws.clone()));
        Ok(runner)
    }

    /// Runs the job of `ws` once, as the user. Nothing happens when the project is not open.
    pub fn run_now(&self, ws: &Workspace, job: JobId) {
        if let Some(runner) = self.runners().get(&ProjectKey::of(ws)) {
            runner.run_now(job);
        }
    }

    pub fn is_open(&self, project: &ProjectKey) -> bool {
        self.runners().contains_key(project)
    }

    pub fn states(&self, ws: &Workspace) -> HashMap<JobId, JobState> {
        self.runners().get(&ProjectKey::of(ws)).map(ScheduleRunner::states).unwrap_or_default()
    }

    /// Of all open projects.
    pub fn failing_checks(&self) -> usize {
        self.runners().values().map(ScheduleRunner::failing_checks).sum()
    }
}
