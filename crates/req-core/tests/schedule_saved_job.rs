//! Saving a check, a folder check or a panel with an interval: nothing is sent while the question waits or after
//! a no, and after a yes each request arrives once per interval.

mod common;

use common::{Fixture, path};
use req_core::dashboard_panel_extract::ExtractRule;
use req_core::dashboard_panel_store::{Panel, PanelRef, save_panel};
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::schedule_runner::{JobId, RunnerTiming, ScheduleRunner};
use req_core::schedule_saved_job::start_saved_job;
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use req_core::send_gateway::ConfirmSend;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MINUTE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug)]
enum Kind {
    Check,
    Folder,
    Panel,
}

type Hits = Arc<Mutex<Vec<(String, Instant)>>>;

struct Run {
    f: Fixture,
    hits: Hits,
    runner: ScheduleRunner,
}

impl Run {
    /// The runner is at work before anything is saved, like in the app.
    fn new() -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let hits = Hits::default();
        let counted = hits.clone();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                counted.lock().unwrap().push((request.url().to_string(), Instant::now()));
                let _ = request.respond(tiny_http::Response::from_string(r#"{"data":[{"day":"Mon","orders":1}]}"#));
            }
        });
        let f = Fixture::new();
        f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
        for name in ["one", "two"] {
            let doc = RequestDoc { method: "POST".into(), url: format!("{{{{base}}}}/{name}"), ..Default::default() };
            f.ws.write_request(&path(&format!("shop/orders/{name}")), &doc).unwrap();
        }
        let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
        let runner = ScheduleRunner::start(log, RunnerTiming { minute: MINUTE, rescan: Duration::from_millis(20) }, Arc::new(|_| {})).unwrap();
        runner.set_workspace(Some(f.ws.clone()));
        Self { f, hits, runner }
    }

    fn save(&self, kind: Kind, every: Option<u32>) -> JobId {
        let request = if matches!(kind, Kind::Folder) { "shop/orders" } else { "shop/orders/one" };
        if let Kind::Panel = kind {
            let id = PanelRef::new("shop", "orders").unwrap();
            let rule = ExtractRule { items: Some("$.data[*]".into()), x: Some("$.day".into()), y: Some("$.orders".into()), value: None };
            save_panel(&self.f.ws, &id, &Panel { title: "Orders".into(), request: request.into(), environment: Some("dev".into()), refresh_minutes: every, rule, ..Default::default() }).unwrap();
            return JobId::Panel(id);
        }
        save_check(&self.f.ws, ScheduledCheck { request: request.into(), folder: matches!(kind, Kind::Folder), environment: Some("dev".into()), every_minutes: every.unwrap(), expect_status: 200 }).unwrap();
        JobId::Check(request.into())
    }

    /// The user thinks for a while, then answers. Returns how much was sent until then.
    fn start(&self, job: JobId, answer: bool) -> usize {
        let (hits, asked) = (self.hits.clone(), Arc::new(Mutex::new(Vec::new())));
        let seen = asked.clone();
        let ask: ConfirmSend = Arc::new(move |_| {
            std::thread::sleep(MINUTE * 2);
            seen.lock().unwrap().push(hits.lock().unwrap().len());
            answer
        });
        start_saved_job(&self.f.ws, job, &ask, |job| self.runner.run_now(job)).unwrap();
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "one question");
        asked[0]
    }

    fn times_of(&self, url: &str) -> Vec<Instant> {
        self.hits.lock().unwrap().iter().filter(|(hit, _)| hit == url).map(|(_, at)| *at).collect()
    }
}

fn sends_nothing_without_a_yes(kind: Kind) {
    let run = Run::new();
    let job = run.save(kind, Some(1));
    assert_eq!(run.start(job, false), 0, "{kind:?}: sent before the answer");
    std::thread::sleep(MINUTE * 3);
    assert_eq!(run.hits.lock().unwrap().len(), 0, "{kind:?}: sent after a no");
}

fn sends_once_per_interval_after_a_yes(kind: Kind) {
    let run = Run::new();
    let job = run.save(kind, Some(1));
    assert_eq!(run.start(job, true), 0, "{kind:?}: sent before the answer");
    let urls: &[&str] = if matches!(kind, Kind::Folder) { &["/one", "/two"] } else { &["/one"] };
    let deadline = Instant::now() + Duration::from_secs(20);
    while urls.iter().any(|url| run.times_of(url).len() < 4) {
        assert!(Instant::now() < deadline, "{kind:?}: too few runs");
        std::thread::sleep(Duration::from_millis(10));
    }
    for url in urls {
        for pair in run.times_of(url).windows(2) {
            let gap = pair[1] - pair[0];
            assert!(gap > MINUTE / 2 && gap < MINUTE * 2, "{kind:?} {url}: {gap:?} between two runs");
        }
    }
    assert!(run.hits.lock().unwrap().iter().all(|(url, _)| urls.contains(&url.as_str())));
}

#[test]
fn a_check_waits_for_the_yes() {
    sends_nothing_without_a_yes(Kind::Check);
    sends_once_per_interval_after_a_yes(Kind::Check);
}

#[test]
fn a_folder_check_waits_for_the_yes() {
    sends_nothing_without_a_yes(Kind::Folder);
    sends_once_per_interval_after_a_yes(Kind::Folder);
}

#[test]
fn a_panel_with_an_interval_waits_for_the_yes() {
    sends_nothing_without_a_yes(Kind::Panel);
    sends_once_per_interval_after_a_yes(Kind::Panel);
}

/// Without an interval saving is one send of the user, like "Refresh now".
#[test]
fn a_panel_without_an_interval_is_fetched_once() {
    let run = Run::new();
    let job = run.save(Kind::Panel, None);
    let ask: ConfirmSend = Arc::new(|_| unreachable!("there is nothing to approve"));
    start_saved_job(&run.f.ws, job, &ask, |job| run.runner.run_now(job)).unwrap();
    std::thread::sleep(MINUTE * 3);
    assert_eq!(run.hits.lock().unwrap().len(), 1);
}
