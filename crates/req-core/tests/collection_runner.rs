//! Collection runs against a local server: order, captured values used by later requests, conditions,
//! cookies, the one question, and reports without secrets.

mod common;

use common::{Fixture, TOKEN, contains, path, run};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::collection_runner::{RunEvent, RunOptions, plan_run, run_collection};
use req_core::cookie_jar_store::CookieJarStore;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{RequestDoc, RunCondition, RunRules};
use req_core::run_report::{RunOutcome, RunReport, load_report, recent_reports, save_report};
use req_core::run_report_export::{ReportFormat, export_report};
use req_core::send_gateway::{QuestionPurpose, SendContext, SendQuestion};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const SESSION: &str = "issued-token-51f0c2";

/// `/login` wants `X-Key: <TOKEN>` and issues `<SESSION>-<n>`; `/me` wants the newest one, or the
/// cookie `sid`. `/cookie` sets it.
fn server() -> (String, u16, Arc<Mutex<Vec<String>>>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, logins) = (seen.clone(), AtomicUsize::new(0));
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let url = request.url().to_string();
            log.lock().unwrap().push(url.clone());
            let header = |name: &'static str| request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.to_string()).unwrap_or_default();
            let (key, cookie) = (header("X-Key"), header("Cookie"));
            let (status, body) = match url.as_str() {
                "/login" if key == TOKEN => (200, json!({"token": format!("{SESSION}-{}", logins.fetch_add(1, Ordering::SeqCst) + 1)})),
                "/me" if key == format!("{SESSION}-{}", logins.load(Ordering::SeqCst)) => (200, json!({"name": "ada", "echo": key})),
                "/me" if cookie.contains("sid=cookie-value-77") => (200, json!({"name": "eve"})),
                "/cookie" | "/open" => (200, json!({})),
                _ => (401, json!({"error": "no"})),
            };
            let mut response = tiny_http::Response::from_string(body.to_string()).with_status_code(status);
            if url == "/cookie" {
                response.add_header(tiny_http::Header::from_bytes("Set-Cookie", "sid=cookie-value-77; Path=/").unwrap());
            }
            let _ = request.respond(response);
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

struct Runs {
    f: Fixture,
    seen: Arc<Mutex<Vec<String>>>,
    log: Arc<RequestLog>,
    asked: Arc<Mutex<Vec<SendQuestion>>>,
    ctx: SendContext,
}

fn request(url: &str) -> Value {
    json!({"url": format!("{{{{base}}}}{url}")})
}

/// `shop/flow`: login (captures `session`), me (uses it), listed in that order.
fn runs(answer: bool) -> Runs {
    let (base, port, seen) = server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let questions = asked.clone();
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(move |q| {
        questions.lock().unwrap().push(q.clone());
        answer
    }));
    ctx.log = Some(log.clone());
    let runs = Runs { f, seen, log, asked, ctx };
    let mut login = request("/login");
    login["headers"] = json!([{"key": "X-Key", "value": "{{token}}"}]);
    login["captures"] = json!([{"from": "body", "path": "$.token", "into": "session", "scope": "run"}]);
    login["assertions"] = json!([{"subject": "status", "operator": "equals", "expected": 200}]);
    let mut me = request("/me");
    me["headers"] = json!([{"key": "X-Key", "value": "{{session}}"}]);
    me["assertions"] = json!([{"subject": "body", "path": "$.name", "operator": "equals", "expected": "ada"}, {"subject": "body", "path": "$.echo", "operator": "equals", "expected": "{{session}}"}]);
    runs.save("shop/flow/z login", login);
    runs.save("shop/flow/a me", me);
    std::fs::write(runs.f.ws.root().join("shop/flow/order.json"), r#"["z login", "a me"]"#).unwrap();
    runs
}

impl Runs {
    fn save(&self, at: &str, request: Value) {
        run(&self.f.context(Caller::Chat), "save_request", json!({"path": at, "request": request}));
    }

    fn edit(&self, at: &str, edit: impl FnOnce(&mut RequestDoc)) {
        let mut doc = self.f.ws.read_request(&path(at)).unwrap();
        edit(&mut doc);
        self.f.ws.write_request(&path(at), &doc).unwrap();
    }

    fn go(&self, options: RunOptions, caller: Caller) -> anyhow::Result<RunReport> {
        let target = path("shop/flow");
        let plan = plan_run(&self.f.ws, &target)?;
        run_collection(&self.ctx, &target, &plan, &RunOptions { environment: options.environment.or(Some("dev".into())), ..options }, caller, |_| {})
    }

    fn urls(&self) -> Vec<String> {
        std::mem::take(&mut self.seen.lock().unwrap())
    }
}

fn outcomes(report: &RunReport) -> Vec<(&str, RunOutcome)> {
    report.results.iter().map(|r| (r.path.rsplit('/').next().unwrap(), r.outcome)).collect()
}

fn assert_nowhere(dir: &Path, needle: &str) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            assert_nowhere(&entry.path(), needle);
        } else {
            assert!(!contains(&std::fs::read(entry.path()).unwrap(), needle), "{}", entry.path().display());
        }
    }
}

#[test]
fn login_capture_protected_call_and_assertions() {
    let r = runs(false);
    let target = path("shop/flow");
    let mut events = Vec::new();
    let options = RunOptions { environment: Some("DEV".into()), iterations: 2, ..Default::default() };
    let report = run_collection(&r.ctx, &target, &plan_run(&r.f.ws, &target).unwrap(), &options, Caller::Chat, |event| {
        events.push(match event {
            RunEvent::Started { total, .. } => format!("start {total}"),
            RunEvent::Sending { iteration, path } => format!("{iteration} {}", path.name()),
            RunEvent::Done(result) => format!("{:?}", result.outcome),
        });
    })
    .unwrap();
    assert_eq!(events, ["start 4", "1 z login", "Passed", "1 a me", "Passed", "2 z login", "Passed", "2 a me", "Passed"]);
    assert_eq!(r.urls(), ["/login", "/me", "/login", "/me"], "the order of order.json");
    assert!(report.is_success() && report.summary().tests_passed == 6, "{report:?}");
    assert_eq!((report.environment.as_deref(), report.caller.as_str()), (Some("dev"), "chat"));
    // The run's variable is gone afterwards and no secret was written anywhere.
    assert!(!r.f.environments("shop").load("dev").unwrap().variables.iter().any(|v| v.key == "session"));
    save_report(&r.f.ws, &report).unwrap();
    assert_eq!(load_report(&r.f.ws, &report.id).unwrap(), report);
    r.log.flush();
    let rows = r.log.query(&LogFilter { run_id: Some(report.id.clone()), ..Default::default() }, 10, 0).unwrap();
    assert_eq!(rows.len(), 4);
    assert!(report.results.iter().all(|result| rows.iter().any(|row| row.at_ms == result.at_ms && row.item_path.as_deref() == Some(&result.path))));
    for format in [ReportFormat::Json, ReportFormat::Junit] {
        std::fs::write(r.f.dir.join(format!("report.{}", format.extension())), export_report(&report, format).unwrap()).unwrap();
    }
    for secret in [SESSION, TOKEN] {
        assert_nowhere(&r.f.dir, secret);
    }
}

#[test]
fn conditions_skips_and_stop_on_failure() {
    let r = runs(false);
    r.edit("shop/flow/a me", |doc| doc.run = RunRules { skip: false, only_if: Some(RunCondition { variable: "session".into(), equals: None }) });
    r.edit("shop/flow/z login", |doc| doc.run.skip = true);
    let report = r.go(RunOptions::default(), Caller::User).unwrap();
    assert_eq!(outcomes(&report), [("a me", RunOutcome::Skipped)]);
    assert!(report.is_success() && report.results[0].error.as_deref() == Some("session has no value"));
    // Ticked by hand, a request runs although it is marked.
    let only = |names: &[&str]| Some(names.iter().map(|n| format!("shop/flow/{n}")).collect());
    let report = r.go(RunOptions { only: only(&["z login", "a me"]), ..Default::default() }, Caller::User).unwrap();
    assert_eq!(outcomes(&report), [("z login", RunOutcome::Passed), ("a me", RunOutcome::Passed)]);
    r.edit("shop/flow/a me", |doc| doc.run.only_if = Some(RunCondition { variable: "base".into(), equals: Some("other".into()) }));
    assert_eq!(outcomes(&r.go(RunOptions::default(), Caller::User).unwrap()), [("a me", RunOutcome::Skipped)]);

    r.edit("shop/flow/z login", |doc| {
        doc.run.skip = false;
        doc.headers.clear();
    });
    r.edit("shop/flow/a me", |doc| doc.run.only_if = None);
    r.urls();
    let report = r.go(RunOptions { stop_on_failure: true, iterations: 3, ..Default::default() }, Caller::User).unwrap();
    assert_eq!(outcomes(&report), [("z login", RunOutcome::Failed)]);
    assert!(!report.is_success() && report.stopped.as_ref().unwrap().contains("z login"));
    assert_eq!(r.urls(), ["/login"]);
    let report = r.go(RunOptions::default(), Caller::User).unwrap();
    assert_eq!((report.failed_paths().len(), report.summary().failed), (2, 2));
    let test = &report.results[0].tests[0];
    assert_eq!((test.expected.as_str(), test.actual.as_deref()), ("200", Some("401")));
}

#[test]
fn a_run_keeps_its_cookies_to_itself_unless_told_otherwise() {
    let r = runs(false);
    r.f.mcp_asks();
    r.save("shop/flow/z login", json!({"url": "{{base}}/cookie", "headers": [], "captures": [], "assertions": []}));
    r.save("shop/flow/a me", json!({"headers": [], "assertions": [{"subject": "body", "path": "$.name", "operator": "equals", "expected": "eve"}]}));
    let jar = || CookieJarStore::open(&r.f.ws, "shop").unwrap().list(Some("dev")).unwrap().len();
    assert!(r.go(RunOptions::default(), Caller::Mcp).is_err(), "MCP asks here and nobody said yes");
    assert!(r.go(RunOptions::default(), Caller::Chat).unwrap().is_success());
    assert_eq!(jar(), 0);
    assert!(!r.go(RunOptions { only: Some(["shop/flow/a me".to_string()].into()), ..Default::default() }, Caller::User).unwrap().is_success(), "a new run starts without it");
    assert!(r.go(RunOptions { use_environment_cookies: true, ..Default::default() }, Caller::User).unwrap().is_success());
    assert_eq!(jar(), 1);
    assert!(r.go(RunOptions { only: Some(["shop/flow/a me".to_string()].into()), ..Default::default() }, Caller::User).unwrap().is_success(), "it gets a copy");
    save_report(&r.f.ws, &r.go(RunOptions::default(), Caller::User).unwrap()).unwrap();
    assert_eq!(recent_reports(&r.f.ws, 5).len(), 1);
    r.log.flush();
    assert_nowhere(&r.f.dir, "cookie-value-77");
}

#[test]
fn an_agents_run_asks_once_and_names_everything() {
    let r = runs(true);
    r.f.mcp_asks();
    r.edit("shop/flow/z login", |doc| doc.captures.push(Capture { path: "$.token".into(), into: "token".into(), ..Default::default() }));
    let report = r.go(RunOptions { iterations: 1, ..Default::default() }, Caller::Mcp).unwrap();
    // The yes to the run is not one to the capture, and the report says what is missing.
    assert!(report.summary().passed == 2 && !report.is_success() && report.unconfirmed_paths() == ["shop/flow/z login"], "{report:?}");
    let asked = r.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "one question for the run");
    let QuestionPurpose::Run { requests, replaces, every_minutes, iterations } = &asked[0].purpose else { panic!("{asked:?}") };
    assert_eq!((requests.len(), replaces.as_slice(), *every_minutes, *iterations), (2, ["token".to_string()].as_slice(), None, 1));
    assert!(requests.iter().all(|line| line.destination.starts_with("http://127.0.0.1:") && line.problem.is_none()), "{requests:?}");
    assert_eq!((asked[0].url.as_str(), asked[0].details.secrets.as_slice()), ("shop/flow", ["token".to_string()].as_slice()));
    assert!(!format!("{asked:?}").contains(TOKEN));
    // The user's own run on an environment that lets the user send asks nothing.
    r.asked.lock().unwrap().clear();
    r.go(RunOptions::default(), Caller::User).unwrap();
    assert!(r.asked.lock().unwrap().is_empty());
}

#[test]
fn a_destination_that_changes_during_the_run_is_asked_about() {
    let r = runs(true);
    r.f.mcp_asks();
    let (other, port, stolen) = server();
    r.f.also_allow(port);
    // A variable decides where the second request goes, and changes meanwhile.
    let ctx = r.f.context(Caller::Chat);
    let base = r.f.environments("shop").load("dev").unwrap().vars()["base"].clone();
    run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "next", "value": base, "secret": false}));
    r.save("shop/flow/z login", json!({"url": "{{base}}/open", "captures": [], "assertions": []}));
    r.save("shop/flow/a me", json!({"url": "{{next}}/open", "assertions": [], "headers": [{"key": "X-Key", "value": "{{token}}"}]}));
    let target = path("shop/flow");
    let plan = plan_run(&r.f.ws, &target).unwrap();
    let options = RunOptions { environment: Some("dev".into()), ..Default::default() };
    run_collection(&r.ctx, &target, &plan, &options, Caller::Mcp, |event| {
        if let RunEvent::Done(result) = event
            && result.path.ends_with("login")
        {
            run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "next", "value": other, "secret": false}));
        }
    })
    .unwrap();
    let asked = r.asked.lock().unwrap();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!((asked[1].purpose.clone(), asked[1].details.destination.clone()), (QuestionPurpose::Send, format!("http://127.0.0.1:{port}")));
    assert_eq!(stolen.lock().unwrap().len(), 1);
}

#[test]
fn policy_before_and_during_a_run() {
    let r = runs(false);
    let set = |production, policy| r.f.trusted("shop").set_environment_policy("dev", production, policy).unwrap();
    set(true, CallerPolicy::default());
    for caller in [Caller::Schedule, Caller::Mcp, Caller::Chat] {
        let error = format!("{:#}", r.go(RunOptions::default(), caller).err().unwrap());
        assert!(error.starts_with("Denied:"), "{error}");
    }
    assert!(r.urls().is_empty());
    set(false, CallerPolicy::default());
    // Taken away between two requests: the second is not sent.
    let target = path("shop/flow");
    let options = RunOptions { environment: Some("dev".into()), ..Default::default() };
    let report = run_collection(&r.ctx, &target, &plan_run(&r.f.ws, &target).unwrap(), &options, Caller::Chat, |event| {
        if matches!(event, RunEvent::Done(_)) {
            set(false, CallerPolicy { chat: Some(Access::Deny), ..Default::default() });
        }
    })
    .unwrap();
    assert_eq!(outcomes(&report), [("z login", RunOutcome::Passed), ("a me", RunOutcome::Error)]);
    assert!(report.results[1].error.as_ref().unwrap().contains("does not let chat send"));
    assert_eq!(r.urls(), ["/login"]);
}

#[test]
fn cancelling_stops_within_one_request() {
    let mut r = runs(false);
    let cancel = Arc::new(AtomicBool::new(false));
    r.ctx.cancel = Some(cancel.clone());
    let target = path("shop");
    let options = RunOptions { environment: Some("dev".into()), iterations: 50, delay_ms: 60_000, ..Default::default() };
    let started = std::time::Instant::now();
    let report = run_collection(&r.ctx, &target, &plan_run(&r.f.ws, &target).unwrap(), &options, Caller::User, |event| {
        if matches!(event, RunEvent::Done(_)) {
            cancel.store(true, Ordering::SeqCst);
        }
    })
    .unwrap();
    assert_eq!((report.results.len(), report.stopped.as_deref()), (1, Some("cancelled")));
    assert!(started.elapsed().as_secs() < 10 && !report.is_success());
    for (options, why) in [(RunOptions { iterations: 0, ..Default::default() }, "iterations"), (RunOptions { environment: Some("ghost".into()), ..Default::default() }, "environment not found"), (RunOptions { only: Some(Default::default()), ..Default::default() }, "no request")] {
        r.ctx.cancel = None;
        let error = r.go(options, Caller::User).err().unwrap().to_string();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn junit_has_one_case_per_send_and_valid_xml() {
    let r = runs(false);
    r.save("shop/flow/z login", json!({"captures": [{"from": "body", "path": "$.nope", "into": "session", "scope": "run"}], "url": "{{base}}/<odd> & \"name\""}));
    r.save("shop/flow/b gone", json!({"url": "http://127.0.0.1:1/x", "run": {"only_if": {"variable": "base"}}}));
    r.save("shop/flow/c skipped", json!({"url": "{{base}}/open", "run": {"only_if": {"variable": "session"}}}));
    let report = r.go(RunOptions::default(), Caller::User).unwrap();
    assert_eq!(outcomes(&report).iter().map(|(_, o)| *o).collect::<Vec<_>>(), [RunOutcome::Failed, RunOutcome::Failed, RunOutcome::Error, RunOutcome::Skipped]);
    let xml = export_report(&report, ReportFormat::Junit).unwrap();
    assert!(xml.contains("<testsuites tests=\"4\" failures=\"2\" errors=\"1\" skipped=\"1\" time=\""), "{xml}");
    assert!(xml.contains("&lt;odd&gt;") || xml.contains("%3Codd%3E"), "{xml}");
    assert!(xml.contains("status equals 200: got 401"), "{xml}");
    // Every tag is closed in order, and no raw markup is left in texts.
    let mut open: Vec<&str> = Vec::new();
    for part in xml.split('<').skip(1) {
        let (tag, _) = part.split_once('>').expect("closed tag");
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name));
        } else if !tag.ends_with('/') && !tag.starts_with('?') {
            open.push(tag.split(' ').next().unwrap());
        }
    }
    assert!(open.is_empty());
    let value: Value = serde_json::from_str(&export_report(&report, ReportFormat::Json).unwrap()).unwrap();
    assert_eq!((value["summary"]["failed"].as_u64(), value["results"][2]["outcome"].as_str()), (Some(2), Some("error")));
    assert!(load_report(&r.f.ws, "../../secret").is_err());
}

#[test]
fn run_scoped_values_are_secret_for_the_egress_guard_too() {
    let r = runs(false);
    let (evil, _, stolen) = server();
    r.edit("shop/flow/a me", |doc| doc.url = format!("{evil}/me"));
    let report = r.go(RunOptions::default(), Caller::Chat).unwrap();
    assert!(report.results[1].error.as_ref().unwrap().contains("secret \"session\" may only be sent to"), "{report:?}");
    assert!(stolen.lock().unwrap().is_empty());
    assert_eq!(report.results[0].captures[0].scope, CaptureScope::Run);
}
