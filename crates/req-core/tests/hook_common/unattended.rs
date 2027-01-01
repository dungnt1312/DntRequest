//! Runs nobody watches: the command line and schedules.

use super::Shop;
use req_core::command_line_run::run_from_command_line;
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::{JobId, RunnerTiming, ScheduleRunner};
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Exit code and output of a run of `shop/auth` with `dev`.
pub fn cli(shop: &Shop, more: &[&str]) -> (i32, String) {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let args: Vec<String> = ["shop/auth", "--env", "dev"].iter().chain(more).map(|arg| arg.to_string()).collect();
    let code = run_from_command_line(&args, Some(shop.f.ws.root()), &shop.f.data_dir, &mut out, &mut errors);
    (code, String::from_utf8([out, errors].concat()).unwrap())
}

/// Why the first run of `job` failed.
pub fn wait_for(shop: &Shop, job: &JobId) -> Option<String> {
    let runner = ScheduleRunner::start(shop.log.clone(), RunnerTiming::default(), Arc::new(|_| {})).unwrap();
    runner.set_workspace(Some(shop.f.ws.clone()));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let state = runner.states().get(job).cloned().unwrap_or_default();
        if state.last_run_ms.is_some() {
            return state.last_error;
        }
        assert!(Instant::now() < deadline, "the job did not run");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A check the user has approved.
pub fn scheduled(shop: &Shop, request: &str, folder: bool, environment: &str) -> JobId {
    save_check(&shop.f.ws, ScheduledCheck { request: request.into(), folder, environment: Some(environment.into()), every_minutes: 1, expect_status: 200 }).unwrap();
    let job = JobId::Check(request.into());
    prepare_approval(&shop.f.ws, &job).unwrap().commit(&shop.f.ws).unwrap();
    job
}
