//! Schedules of several open projects: each runs its own, and only opening or closing a project changes what runs.

mod common;

use common::{Fixture, path};
use req_core::project_ref::{ProjectKey, ProjectRef};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_project_runners::ProjectRunners;
use req_core::schedule_runner::{JobId, RunnerTiming};
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use req_core::workspace_store::Workspace;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A project with the check `shop/ping`, and how often its server was asked.
struct Project {
    f: Fixture,
    hits: Arc<AtomicUsize>,
}

fn job() -> JobId {
    JobId::Check("shop/ping".into())
}

impl Project {
    fn new(approved: bool) -> Self {
        let f = Fixture::new();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = request.respond(tiny_http::Response::from_string("pong").with_status_code(500));
            }
        });
        f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
        f.ws.write_request(&path("shop/ping"), &RequestDoc { url: "{{base}}/ping".into(), ..Default::default() }).unwrap();
        save_check(&f.ws, ScheduledCheck { request: "shop/ping".into(), folder: false, environment: Some("dev".into()), every_minutes: 1, expect_status: 200 }).unwrap();
        if approved {
            prepare_approval(&f.ws, &job()).unwrap().commit(&f.ws).unwrap();
        }
        Self { f, hits }
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

type Events = Arc<Mutex<Vec<(ProjectRef, String)>>>;

/// The log lies in the folder of `home`.
fn runners(home: &Project, minute: Duration) -> (ProjectRunners, Arc<RequestLog>, Events) {
    let log = Arc::new(RequestLog::open(&home.f.dir.join("monitor.sqlite")).unwrap());
    let events = Events::default();
    let kept = events.clone();
    let timing = RunnerTiming { minute, rescan: Duration::from_millis(50) };
    let on_event = Arc::new(move |project: ProjectRef, event: req_core::schedule_runner::ScheduleEvent| {
        if let Some(why) = event.newly_failed {
            kept.lock().unwrap().push((project, why));
        }
    });
    (ProjectRunners::new(log.clone(), timing, Arc::new(|_| false), on_event), log, events)
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn settle() {
    std::thread::sleep(Duration::from_millis(500));
}

const SHORT: Duration = Duration::from_millis(60);
const LONG: Duration = Duration::from_secs(3_600);

#[test]
fn each_project_runs_only_its_own_approved_jobs() {
    let (approved, waiting) = (Project::new(true), Project::new(false));
    let (runners, log, events) = runners(&approved, SHORT);
    runners.sync(&[approved.f.ws.clone(), waiting.f.ws.clone()]).unwrap();
    wait_until("two runs", || approved.hits() >= 2);
    wait_until("the other one waits", || runners.states(&waiting.f.ws).get(&job()).is_some_and(|state| state.needs_approval.is_some()));
    settle();
    assert_eq!(waiting.hits(), 0, "the same job was approved in the other project only");
    assert_eq!(runners.failing_checks(), 1);
    assert_eq!(*events.lock().unwrap(), [(ProjectRef::of(&approved.f.ws), "expected status 200, got 500".to_string())]);
    log.flush();
    let rows = log.query(&LogFilter::default(), 100, 0).unwrap();
    assert!(!rows.is_empty() && rows.iter().all(|row| row.project == Some(ProjectKey::of(&approved.f.ws))));
    // As the user, where the user pressed it.
    runners.run_now(&waiting.f.ws, job());
    wait_until("the manual run", || waiting.hits() == 1);
}

#[test]
fn closing_one_project_leaves_the_other_running() {
    let (left, stays) = (Project::new(true), Project::new(true));
    let (runners, ..) = runners(&left, SHORT);
    runners.sync(&[left.f.ws.clone(), stays.f.ws.clone()]).unwrap();
    wait_until("both run", || left.hits() >= 1 && stays.hits() >= 1);
    runners.sync(&[stays.f.ws.clone()]).unwrap();
    assert!(!runners.is_open(&ProjectKey::of(&left.f.ws)) && runners.states(&left.f.ws).is_empty());
    // One request may have been on its way.
    settle();
    let (before, other) = (left.hits(), stays.hits());
    wait_until("the other goes on", || stays.hits() > other + 1);
    assert_eq!(left.hits(), before);
    runners.run_now(&left.f.ws, job());
    settle();
    assert_eq!(left.hits(), before, "a closed project runs nothing, not even on demand");
}

#[test]
fn a_second_panel_starts_nothing() {
    let (one, two) = (Project::new(true), Project::new(true));
    let (runners, ..) = runners(&one, LONG);
    let (a, b) = (one.f.ws.clone(), two.f.ws.clone());
    runners.sync(&[a.clone(), b.clone()]).unwrap();
    wait_until("the first runs", || one.hits() == 1 && two.hits() == 1);
    let spelled = Workspace::open(a.root().to_string_lossy().to_uppercase()).unwrap().with_data_dir(a.data_dir());
    // More panels, another order (the focus moved), one panel less.
    for open in [vec![a.clone(), a.clone(), b.clone()], vec![b.clone(), a.clone()], vec![b.clone(), spelled], vec![a, b]] {
        runners.sync(&open).unwrap();
        settle();
        assert_eq!((one.hits(), two.hits()), (1, 1));
    }
}
