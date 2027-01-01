//! The runner against a local server, with a "minute" of a few milliseconds.

mod common;

use common::{Fixture, TOKEN, contains, path};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::dashboard_panel_extract::ExtractRule;
use req_core::dashboard_panel_store::{ChartKind, Panel, PanelRef, save_panel};
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::{JobId, JobState, RunnerTiming, ScheduleEvent, ScheduleRunner};
use req_core::send_gateway::QuestionPurpose;
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// `/stats` answers JSON that echoes the `X-Key` header; `/down` answers 500.
fn server() -> (String, u16, Arc<AtomicUsize>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            counted.fetch_add(1, Ordering::SeqCst);
            let key = request.headers().iter().find(|h| h.field.equiv("x-key")).map(|h| h.value.to_string()).unwrap_or_default();
            let body = format!(r#"{{"data":[{{"day":"Mon {key}","orders":12}},{{"day":"Tue","orders":7}}]}}"#);
            let status = if request.url().starts_with("/down") { 500 } else { 200 };
            let _ = request.respond(tiny_http::Response::from_string(body).with_status_code(status));
        }
    });
    (format!("http://127.0.0.1:{port}"), port, hits)
}

struct Run {
    f: Fixture,
    log: Arc<RequestLog>,
    events: Arc<Mutex<Vec<ScheduleEvent>>>,
    hits: Arc<AtomicUsize>,
}

impl Run {
    fn new() -> Self {
        let f = Fixture::new();
        let (base, port, hits) = server();
        f.shop_dev(&base, port);
        for name in ["stats", "down"] {
            let doc = RequestDoc { url: format!("{{{{base}}}}/{name}"), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() };
            f.ws.write_request(&path(&format!("shop/{name}")), &doc).unwrap();
        }
        let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
        Self { f, log, events: Default::default(), hits }
    }

    fn project(&self) -> ProjectKey {
        ProjectKey::of(&self.f.ws)
    }

    fn start(&self) -> ScheduleRunner {
        let events = self.events.clone();
        let timing = RunnerTiming { minute: Duration::from_millis(60), rescan: Duration::from_millis(50) };
        let runner = ScheduleRunner::start(self.log.clone(), timing, Arc::new(move |e| events.lock().unwrap().push(e))).unwrap();
        runner.set_workspace(Some(self.f.ws.clone()));
        runner
    }

    fn panel(&self, minutes: Option<u32>) -> PanelRef {
        let id = PanelRef::new("shop", "orders").unwrap();
        let rule = ExtractRule { items: Some("$.data[*]".into()), x: Some("$.day".into()), y: Some("$.orders".into()), value: None };
        let panel = Panel { title: "Orders".into(), request: "shop/stats".into(), environment: Some("dev".into()), refresh_minutes: minutes, rule, chart: ChartKind::Bar, ..Default::default() };
        save_panel(&self.f.ws, &id, &panel).unwrap();
        if minutes.is_some() {
            self.approve(&JobId::Panel(id.clone()));
        }
        id
    }

    /// What the user's "Approve" does.
    fn approve(&self, job: &JobId) {
        prepare_approval(&self.f.ws, job).unwrap().commit(&self.f.ws).unwrap();
    }

    fn state(&self, runner: &ScheduleRunner, job: &JobId) -> JobState {
        runner.states().get(job).cloned().unwrap_or_default()
    }

    fn outcomes(&self) -> Vec<(String, String)> {
        self.log.flush();
        self.log.query(&LogFilter::default(), 1000, 0).unwrap().into_iter().map(|r| (r.caller, r.outcome)).collect()
    }
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn panel_refreshes_at_its_interval_and_stores_masked_points() {
    let run = Run::new();
    let id = run.panel(Some(2));
    let runner = run.start();
    wait_until("three refreshes", || run.log.samples(&run.project(), &id.key(), 0, u64::MAX).unwrap().len() >= 6);
    let samples = run.log.samples(&run.project(), &id.key(), 0, u64::MAX).unwrap();
    assert_eq!((samples[0].1.as_str(), samples[0].2, samples[1].1.as_str()), ("Mon {{token}}", 12.0, "Tue"));
    assert!(run.outcomes().iter().all(|(caller, outcome)| caller == "schedule" && outcome == "ok"));
    let state = runner.states()[&JobId::Panel(id.clone())].clone();
    assert!(state.last_error.is_none() && state.last_ok_ms.is_some());
    assert_eq!(run.log.latest_samples(&run.project(), &id.key()).unwrap().len(), 2);
    assert_eq!(run.log.recent_samples(&run.project(), &id.key(), 3).unwrap().len(), 3);
    drop(runner);
    let after = run.hits.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(run.hits.load(Ordering::SeqCst), after, "a dropped runner sends nothing");
    run.log.flush();
    for name in ["monitor.sqlite", "monitor.sqlite-wal"] {
        assert!(!contains(&std::fs::read(run.f.dir.join(name)).unwrap_or_default(), TOKEN), "{name}");
    }
}

#[test]
fn manual_panel_runs_only_on_demand() {
    let run = Run::new();
    let id = run.panel(None);
    let runner = run.start();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(run.hits.load(Ordering::SeqCst), 0);
    runner.run_now(JobId::Panel(id.clone()));
    wait_until("the manual run", || run.log.samples(&run.project(), &id.key(), 0, u64::MAX).unwrap().len() == 2);
}

#[test]
fn deny_and_ask_policies_are_logged_as_denied() {
    for access in [Access::Deny, Access::Ask] {
        let run = Run::new();
        let policy = CallerPolicy { schedule: Some(access), ..Default::default() };
        let id = run.panel(Some(1));
        run.f.trusted("shop").set_environment_policy("dev", false, policy).unwrap();
        let runner = run.start();
        wait_until("a denied run", || runner.states().get(&JobId::Panel(id.clone())).is_some_and(|s| s.last_error.is_some()));
        assert!(run.outcomes().iter().all(|(caller, outcome)| caller == "schedule" && outcome == "denied"));
        assert_eq!(run.hits.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn failing_check_is_reported_once_until_it_recovers() {
    let run = Run::new();
    let check = |expect| ScheduledCheck { request: "shop/down".into(), folder: false, environment: Some("dev".into()), every_minutes: 1, expect_status: expect };
    let job = JobId::Check("shop/down".into());
    save_check(&run.f.ws, check(200)).unwrap();
    run.approve(&job);
    let runner = run.start();
    wait_until("several failures", || run.hits.load(Ordering::SeqCst) >= 3);
    assert_eq!(runner.failing_checks(), 1);
    let failures = || run.events.lock().unwrap().iter().filter_map(|e| e.newly_failed.clone()).collect::<Vec<_>>();
    assert_eq!(failures(), ["expected status 200, got 500"]);
    save_check(&run.f.ws, check(500)).unwrap();
    run.approve(&job);
    wait_until("recovery", || runner.failing_checks() == 0);
    assert_eq!(runner.states()[&job].last_status, Some(500));
}

/// Deleted by an agent while its request was under way, or a moment before it was due: it has not failed.
#[test]
fn a_deleted_check_is_no_failure() {
    let run = Run::new();
    let job = JobId::Check("shop/slow".into());
    let (f, deleted) = (&run.f, Arc::new(AtomicUsize::new(0)));
    let mut ctx = f.context(Caller::Mcp);
    ctx.confirm_send = Arc::new(|_| true);
    let delete = move || req_core::api_tool_registry::default_registry().run(&ctx, "delete_entry", &serde_json::json!({"kind": "check", "path": "shop/slow"})).unwrap();
    // The server deletes the check before it answers.
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let count = deleted.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            delete();
            count.fetch_add(1, Ordering::SeqCst);
            let _ = request.respond(tiny_http::Response::from_string("{}").with_status_code(500));
        }
    });
    f.ws.write_request(&path("shop/slow"), &RequestDoc { url: format!("http://127.0.0.1:{port}/"), ..Default::default() }).unwrap();
    save_check(&f.ws, ScheduledCheck { request: "shop/slow".into(), folder: false, environment: Some("dev".into()), every_minutes: 1, expect_status: 200 }).unwrap();
    run.approve(&job);
    let runner = run.start();
    wait_until("the deletion", || deleted.load(Ordering::SeqCst) == 1);
    wait_until("the end of the run", || !runner.states().contains_key(&job));
    // As when its turn comes after the deletion.
    runner.run_now(job.clone());
    settle();
    let failures: Vec<_> = run.events.lock().unwrap().iter().filter_map(|e| e.newly_failed.clone()).collect();
    assert!(failures.is_empty(), "{failures:?}");
    assert!(!runner.states().contains_key(&job) && runner.failing_checks() == 0);
    assert_eq!(deleted.load(Ordering::SeqCst), 1, "sent once");
}

fn settle() {
    std::thread::sleep(Duration::from_millis(500));
}

/// H2a: a copied workspace, or an agent with file access, brings its own jobs.
#[test]
fn jobs_from_files_wait_for_the_user() {
    let run = Run::new();
    let folder = run.f.ws.root().join("shop/dashboards");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("checks.json"), r#"{"checks":[{"request":"shop/down","environment":"dev","every_minutes":1}]}"#).unwrap();
    std::fs::write(folder.join("p.panel.json"), r#"{"title":"P","request":"shop/stats","environment":"dev","refresh_minutes":1,"rule":{"value":"$.n"}}"#).unwrap();
    let runner = run.start();
    settle();
    assert_eq!(run.hits.load(Ordering::SeqCst), 0);
    let (check, panel) = (JobId::Check("shop/down".into()), JobId::Panel(PanelRef::new("shop", "p").unwrap()));
    for job in [&check, &panel] {
        assert!(run.state(&runner, job).needs_approval.is_some(), "{job:?}");
    }
    assert_eq!(runner.failing_checks(), 0, "waiting is not failing");

    let question = prepare_approval(&run.f.ws, &check).unwrap().question;
    assert_eq!(question.purpose, QuestionPurpose::Schedule { every_minutes: 1 });
    assert_eq!((question.caller, question.environment.as_deref(), question.details.secrets.as_slice()), (Caller::Schedule, Some("dev"), &["token".to_string()][..]));
    assert!(question.details.destination.starts_with("http://127.0.0.1:"));
    run.approve(&check);
    wait_until("the approved check", || run.hits.load(Ordering::SeqCst) >= 2);
    assert!(run.state(&runner, &check).needs_approval.is_none());
    assert!(run.state(&runner, &panel).needs_approval.is_some());
}

/// H2b: the yes was for the request as it was.
#[test]
fn a_change_after_the_approval_pauses_the_job() {
    let changes: [(&str, fn(&Run)); 5] = [
        ("request", |run| {
            let args = serde_json::json!({"path": "shop/stats", "request": {"method": "POST"}});
            req_core::api_tool_registry::default_registry().run(&run.f.context(Caller::Chat), "save_request", &args).unwrap();
        }),
        ("interval", |run| edit_panel(run, |panel| panel.refresh_minutes = Some(2))),
        ("environment", |run| edit_panel(run, |panel| panel.environment = None)),
        ("rule", |run| edit_panel(run, |panel| panel.rule.x = Some("$.orders".into()))),
        // The request file is the same, but it goes somewhere else now.
        ("destination", |run| {
            let args = serde_json::json!({"collection": "shop", "environment": "dev", "key": "base", "value": server().0, "secret": false});
            req_core::api_tool_registry::default_registry().run(&run.f.context(Caller::Chat), "set_environment_variable", &args).unwrap();
        }),
    ];
    for (what, change) in changes {
        let run = Run::new();
        let id = run.panel(Some(1));
        let runner = run.start();
        wait_until("a first run", || run.hits.load(Ordering::SeqCst) >= 1);
        change(&run);
        let job = JobId::Panel(id);
        wait_until(what, || run.state(&runner, &job).needs_approval.is_some());
        let before = run.hits.load(Ordering::SeqCst);
        settle();
        assert_eq!(run.hits.load(Ordering::SeqCst), before, "{what}");
        if what != "environment" {
            run.approve(&job);
            wait_until("approved again", || run.state(&runner, &job).needs_approval.is_none());
        }
    }
}

fn edit_panel(run: &Run, edit: impl FnOnce(&mut Panel)) {
    let id = PanelRef::new("shop", "orders").unwrap();
    let mut panel = req_core::dashboard_panel_store::load_panel(&run.f.ws, &id).unwrap();
    edit(&mut panel);
    save_panel(&run.f.ws, &id, &panel).unwrap();
}

#[test]
fn an_approval_is_not_taken_over_by_a_panel_put_in_its_place_or_copied() {
    let run = Run::new();
    let id = run.panel(Some(1));
    let file = run.f.ws.root().join("shop/dashboards/orders.panel.json");
    let text = std::fs::read(&file).unwrap();
    // Deleted by the user, then written again by somebody else.
    req_core::dashboard_panel_store::delete_panel(&run.f.ws, &id).unwrap();
    std::fs::write(&file, &text).unwrap();
    std::fs::write(file.with_file_name("copy.panel.json"), &text).unwrap();
    let runner = run.start();
    settle();
    assert_eq!(run.hits.load(Ordering::SeqCst), 0);
    // A rename in the app keeps the yes.
    run.approve(&JobId::Panel(id.clone()));
    let renamed = req_core::dashboard_panel_store::rename_panel(&run.f.ws, &id, "renamed").unwrap();
    wait_until("the renamed panel", || run.state(&runner, &JobId::Panel(renamed.clone())).last_ok_ms.is_some());
}

/// The answer changed between showing the question and the click.
#[test]
fn approving_covers_only_what_was_shown() {
    let run = Run::new();
    let id = run.panel(None);
    edit_panel(&run, |panel| panel.refresh_minutes = Some(1));
    let job = JobId::Panel(id);
    let shown = prepare_approval(&run.f.ws, &job).unwrap();
    run.f.ws.write_request(&path("shop/stats"), &RequestDoc { url: "{{base}}/other".into(), ..Default::default() }).unwrap();
    shown.commit(&run.f.ws).unwrap();
    let runner = run.start();
    settle();
    assert_eq!(run.hits.load(Ordering::SeqCst), 0);
    assert!(run.state(&runner, &job).needs_approval.is_some());
}

/// "Refresh now" is the user sending once; it approves nothing.
#[test]
fn a_manual_refresh_runs_once_as_the_user() {
    let run = Run::new();
    let id = run.panel(None);
    edit_panel(&run, |panel| panel.refresh_minutes = Some(1));
    let runner = run.start();
    let job = JobId::Panel(id);
    wait_until("the pause", || run.state(&runner, &job).needs_approval.is_some());
    runner.run_now(job.clone());
    wait_until("the manual run", || run.state(&runner, &job).last_ok_ms.is_some());
    settle();
    assert_eq!(run.outcomes(), [("user".to_string(), "ok".to_string())]);
    assert!(run.state(&runner, &job).needs_approval.is_some());
}

#[test]
fn production_needs_an_explicit_policy_before_a_schedule_can_be_approved() {
    let run = Run::new();
    let id = run.panel(None);
    edit_panel(&run, |panel| panel.refresh_minutes = Some(1));
    let job = JobId::Panel(id);
    run.f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    let error = prepare_approval(&run.f.ws, &job).err().unwrap().to_string();
    assert!(error.contains("Access > Who can send"), "{error}");
    let allow = CallerPolicy { schedule: Some(Access::Allow), ..Default::default() };
    run.f.trusted("shop").set_environment_policy("dev", true, allow).unwrap();
    run.approve(&job);
    let _runner = run.start();
    wait_until("the allowed run", || run.hits.load(Ordering::SeqCst) >= 1);
}

/// M2: the server escapes what it echoes; the point is stored decoded.
#[test]
fn a_point_label_never_holds_a_decoded_secret() {
    let run = Run::new();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let escaped: String = TOKEN.chars().map(|c| format!("\\u{:04x}", c as u32)).collect();
            let _ = request.respond(tiny_http::Response::from_string(format!(r#"{{"data":[{{"day":"{escaped}","orders":1}}]}}"#)));
        }
    });
    run.f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
    let id = run.panel(Some(1));
    let _runner = run.start();
    wait_until("a point", || !run.log.samples(&run.project(), &id.key(), 0, u64::MAX).unwrap().is_empty());
    assert_eq!(run.log.samples(&run.project(), &id.key(), 0, u64::MAX).unwrap()[0].1, "{{token}}");
}
