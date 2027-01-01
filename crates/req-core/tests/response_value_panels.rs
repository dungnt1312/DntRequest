//! Value panels: numbers taken from the answers of a saved request when they are logged. A real
//! server, the real gateway and a real log file; what is stored is read back from SQLite.

mod common;

use common::{Fixture, TOKEN, contains, path, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::app_paths::now_ms;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::dashboard_panel_store::{ChartKind, Panel, PanelRef, save_panel};
use req_core::monitor_report_export::{csv, summary};
use req_core::monitor_report_summary::{html, markdown};
use req_core::request_captures::{Capture, CaptureScope, CaptureSource};
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::response_value_rule::{Aggregate, ValueRule, ValueSource, preview};
use req_core::response_value_series::{MAX_VALUE_PANELS, ValueSeries, latest_stored_answer, panel_series, value_reports};
use req_core::secret_guess_guard::take_alerts;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::trusted_collection_store::CaptureMode;
use req_core::value_panel_approvals::{confirm_shown_value_panel, save_panel_of_user, waiting_value_panel};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const HOUR: u64 = 3_600_000;

type Answer = Arc<Mutex<(String, Vec<(String, String)>)>>;

/// Every request gets the answer that is set at the moment.
fn server() -> (String, u16, Answer) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let answer = Answer::default();
    let shared = answer.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let (body, headers) = shared.lock().unwrap().clone();
            let mut response = tiny_http::Response::from_string(body);
            for (name, value) in headers {
                response.add_header(tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap());
            }
            let _ = request.respond(response);
        }
    });
    (format!("http://127.0.0.1:{port}"), port, answer)
}

struct Setup {
    f: Fixture,
    log: Arc<RequestLog>,
    answer: Answer,
}

impl Setup {
    fn new() -> Self {
        let (base, port, answer) = server();
        let f = Fixture::new();
        f.shop_dev(&base, port);
        f.ws.write_request(&path("shop/stats"), &RequestDoc { url: "{{base}}/stats".into(), ..Default::default() }).unwrap();
        let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
        Self { f, log, answer }
    }

    fn secret(&self, name: &str, value: &str) {
        self.f.environments("shop").set_variable("dev", name, value, Some(true)).unwrap();
    }

    fn send_as(&self, caller: Caller, body: &str) -> SendOutcome {
        self.answer.lock().unwrap().0 = body.to_string();
        let mut context = SendContext::new(self.f.ws.clone(), Arc::new(|_| true));
        context.log = Some(self.log.clone());
        let stats = path("shop/stats");
        let doc = self.f.ws.read_request(&stats).unwrap();
        send_saved(&context, &stats, &doc, Some("dev"), caller)
    }

    fn send(&self, body: &str) {
        let outcome = self.send_as(Caller::User, body);
        assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    }

    fn panel(&self, name: &str, rule: ValueRule) -> (PanelRef, Panel) {
        let id = PanelRef::new("shop", name).unwrap();
        let panel = value_panel(rule);
        save_panel_of_user(&self.f.ws, &id, &panel).unwrap();
        (id, panel)
    }

    fn series(&self, (id, panel): &(PanelRef, Panel)) -> ValueSeries {
        self.log.flush();
        panel_series(&self.f.ws, &self.log, id, panel, (0, now_ms() + 1), 1).unwrap()
    }

    fn numbers(&self, panel: &(PanelRef, Panel)) -> Vec<f64> {
        self.series(panel).points.iter().map(|p| p.y).collect()
    }

    fn stored(&self) -> Vec<(Option<f64>, bool)> {
        self.log.flush();
        let connection = Connection::open(self.f.dir.join("log.sqlite")).unwrap();
        let mut statement = connection.prepare("SELECT y, hidden FROM value_reading ORDER BY log_id, metric").unwrap();
        statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(Result::unwrap).collect()
    }

    fn tools(&self, caller: Caller) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), ..self.f.context(caller) }
    }
}

fn body_path(path: &str) -> ValueRule {
    ValueRule { path: path.into(), ..Default::default() }
}

fn value_panel(rule: ValueRule) -> Panel {
    Panel { title: "Orders".into(), request: "shop/stats".into(), chart: ChartKind::Line, response_value: Some(rule), ..Default::default() }
}

/// Sends a few milliseconds apart, so that each has a bucket of its own at 1 ms.
fn pause() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

#[test]
fn every_caller_feeds_the_panel_and_answers_without_a_number_are_counted() {
    let s = Setup::new();
    let panel = s.panel("orders", body_path("$.data.total"));
    assert_eq!(s.series(&panel).since_ms, None, "nothing was collected yet");
    for (caller, body) in [
        (Caller::User, json!({"data": {"total": 12}})),
        (Caller::Chat, json!({"data": {"total": "13.5"}})),
        (Caller::Mcp, json!({"data": {"total": "n/a"}})),
        (Caller::Schedule, json!({"data": {"total": -4}})),
        (Caller::User, json!({"data": {}})),
        (Caller::User, json!({"data": {"total": null}})),
        (Caller::User, json!({"data": {"total": "9".repeat(60)}})),
        (Caller::User, json!({"data": {"total": "NaN"}})),
    ] {
        s.send_as(caller, &body.to_string());
        pause();
    }
    s.send("not json");
    let series = s.series(&panel);
    assert_eq!(series.points.iter().map(|p| p.y).collect::<Vec<_>>(), [12., 13.5, -4.]);
    assert_eq!((series.responses, series.missing, series.hidden), (9, 6, 0));
    assert!(series.since_ms.is_some());
}

#[test]
fn a_header_is_a_source_but_never_a_credential_one() {
    let s = Setup::new();
    let header = |name: &str| ValueRule { source: ValueSource::Header, path: name.into(), ..Default::default() };
    let panel = s.panel("left", header("x-ratelimit-remaining"));
    s.answer.lock().unwrap().1 = vec![("X-RateLimit-Remaining".into(), " 59 ".into())];
    s.send("{}");
    assert_eq!(s.numbers(&panel), [59.]);
    for name in ["Set-Cookie", "x-session-id", "X-Csrf-Token", "Authorization", "bad header", ""] {
        let id = PanelRef::new("shop", "bad").unwrap();
        assert!(save_panel(&s.f.ws, &id, &value_panel(header(name))).is_err(), "{name}");
    }
}

#[test]
fn values_are_collected_when_the_log_keeps_no_bodies() {
    let s = Setup::new();
    s.f.trusted("shop").set_capture_mode(CaptureMode::Off).unwrap();
    let panel = s.panel("orders", body_path("$.total"));
    s.send(r#"{"total": 41, "note": "private-remark"}"#);
    assert_eq!(s.numbers(&panel), [41.]);
    let row = s.log.query(&LogFilter::default(), 1, 0).unwrap().remove(0);
    assert_eq!(s.log.detail(row.id).unwrap().unwrap().response_body, None);
    // Nothing but the number: neither the body nor any other text of it is in the file.
    drop(s.log);
    for entry in std::fs::read_dir(&s.f.dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("log.sqlite")) {
        assert!(!contains(&std::fs::read(entry.path()).unwrap(), "private-remark"));
    }
}

#[test]
fn a_number_that_is_or_holds_a_secret_is_never_stored() {
    let s = Setup::new();
    s.secret("pin", "482913");
    s.secret("long", "12345678901234567");
    s.secret("padded", "0077615243");
    s.secret("decimal", "8800.7100");
    let panel = s.panel("orders", body_path("$.total"));
    let hidden = [
        "482913",
        "\"482913\"",
        "9948291377",
        // The same number written in another way.
        "482913.0",
        "4.82913e5",
        "\"000482913\"",
        "-482913",
        // Only the number itself shows the secret, not the text before ...
        "\"4.8291377e7\"",
        // ... or only the text, not the number: nothing says "no value" about a secret either.
        "\"tok-9f8e7d6c5b4a\"",
        // A secret with zeros that a number does not keep.
        "77615243",
        "8800.71",
        // Too long for a float: its digits are rounded, yet most of the secret would be left.
        "9912345678901234567899",
    ];
    for number in hidden {
        s.send(&format!("{{\"total\": {number}}}"));
        pause();
    }
    s.send(r#"{"total": 5, "other": 482913}"#);
    let series = s.series(&panel);
    assert_eq!(series.points.iter().map(|p| p.y).collect::<Vec<_>>(), [5.]);
    assert_eq!((series.responses, series.missing, series.hidden), (hidden.len() as u64 + 1, 0, hidden.len() as u64));
    assert!(s.stored().iter().take(hidden.len()).all(|(y, hidden)| y.is_none() && *hidden), "{:?}", s.stored());
}

#[test]
fn a_captured_value_a_cookie_and_an_oauth_like_value_are_never_stored() {
    let s = Setup::new();
    let capture = Capture { from: CaptureSource::Body, path: "$.otp".into(), into: "otp".into(), scope: CaptureScope::Run, ..Default::default() };
    s.f.ws.write_request(&path("shop/stats"), &RequestDoc { url: "{{base}}/stats".into(), captures: vec![capture], ..Default::default() }).unwrap();
    let otp = s.panel("otp", body_path("$.otp"));
    let copy = s.panel("copy", body_path("$.copy"));
    let session = s.panel("session", body_path("$.session"));
    s.answer.lock().unwrap().1 = vec![("Set-Cookie".into(), "sid=66778899; Path=/".into())];
    // The capture is taken from the very same answer.
    s.send(r#"{"otp": 730155, "copy": "730155", "session": 66778899}"#);
    for panel in [&otp, &copy, &session] {
        let series = s.series(panel);
        assert_eq!((series.points.len(), series.hidden), (0, 1), "{}", panel.0.name);
    }
    assert!(s.stored().iter().all(|(y, _)| y.is_none()));
}

/// A number that only equals a secret after conversion tells an agent something the masked answer does
/// not: it counts as a guess, each candidate once.
#[test]
fn an_agent_cannot_try_candidates_through_a_value_panel() {
    let s = Setup::new();
    s.secret("pin", "482913");
    s.panel("orders", body_path("$.total"));
    take_alerts();
    let of_ours = || take_alerts().into_iter().filter(|a| a.name == "pin").count();
    s.send_as(Caller::Mcp, r#"{"total": 4.82913e5}"#);
    s.send_as(Caller::Mcp, r#"{"total": 4.82913e5}"#);
    assert_eq!(of_ours(), 1);
    s.send_as(Caller::User, r#"{"total": 4.82913e5}"#);
    s.send_as(Caller::Mcp, r#"{"total": 482913}"#);
    assert_eq!(of_ours(), 0, "the mask shows that one already");
}

#[test]
fn stored_bodies_fill_a_new_panel_once() {
    let s = Setup::new();
    s.secret("pin", "482913");
    s.send(r#"{"total": 1}"#);
    pause();
    s.f.trusted("shop").set_capture_mode(CaptureMode::Off).unwrap();
    s.send(r#"{"total": 2}"#);
    pause();
    s.f.trusted("shop").set_capture_mode(CaptureMode::All).unwrap();
    s.send(r#"{"total": "482913"}"#);
    pause();
    let panel = s.panel("orders", body_path("$.total"));
    // The panel is there, but nobody has looked at it yet.
    s.send(r#"{"total": 3}"#);
    let series = s.series(&panel);
    assert_eq!(series.points.iter().map(|p| p.y).collect::<Vec<_>>(), [1., 3.], "the answer without a stored body is not made up");
    assert_eq!((series.responses, series.hidden), (3, 1));
    assert_eq!(s.numbers(&panel), [1., 3.]);
    assert_eq!(s.stored().len(), 3);
}

#[test]
fn the_form_shows_the_newest_answer_with_a_stored_body() {
    let s = Setup::new();
    let latest = |environment| {
        s.log.flush();
        latest_stored_answer(&s.log, &ProjectKey::of(&s.f.ws), "shop/stats", environment).unwrap().map(|found| found.body)
    };
    assert_eq!(latest(None), None);
    s.send(r#"{"total": 1}"#);
    s.send(&format!(r#"{{"total": 2, "echo": "{TOKEN}"}}"#));
    s.f.trusted("shop").set_capture_mode(CaptureMode::Off).unwrap();
    s.send(r#"{"total": 3}"#);
    assert_eq!(latest(Some("DEV")).as_deref(), Some(r#"{"total": 2, "echo": "{{token}}"}"#));
    assert_eq!(latest(Some("prod")), None);
}

#[test]
fn a_new_path_starts_anew_and_a_new_look_keeps_the_history() {
    let s = Setup::new();
    s.f.trusted("shop").set_capture_mode(CaptureMode::Off).unwrap();
    s.panel("orders", body_path("$.a"));
    s.send(r#"{"a": 1, "b": 2}"#);
    let again = s.panel("orders", ValueRule { aggregate: Aggregate::Sum, unit: "orders".into(), ..body_path("$.a") });
    assert_eq!(s.numbers(&again), [1.]);
    let other = s.panel("orders", body_path("$.b"));
    assert!(s.numbers(&other).is_empty());
}

#[test]
fn a_panel_with_an_environment_reads_its_answers_only() {
    let s = Setup::new();
    s.f.trusted("shop").set_capture_mode(CaptureMode::Off).unwrap();
    let id = PanelRef::new("shop", "prod").unwrap();
    let panel = Panel { environment: Some("prod".into()), ..value_panel(body_path("$.total")) };
    save_panel_of_user(&s.f.ws, &id, &panel).unwrap();
    let any = s.panel("any", body_path("$.total"));
    s.send(r#"{"total": 7}"#);
    assert!(s.numbers(&(id, panel)).is_empty());
    assert_eq!(s.numbers(&any), [7.]);
}

#[test]
fn a_request_has_at_most_twenty_value_panels() {
    let s = Setup::new();
    for i in 0..MAX_VALUE_PANELS {
        s.panel(&format!("p{i:02}"), body_path(&format!("$.v{i}")));
    }
    let extra = value_panel(body_path("$.x"));
    let error = save_panel(&s.f.ws, &PanelRef::new("shop", "one more").unwrap(), &extra).unwrap_err().to_string();
    assert!(error.contains("20"), "{error}");
    s.panel("p00", body_path("$.changed"));
    // A file that came with a copied folder does not get past the limit either.
    let folder = s.f.ws.root().join("shop/dashboards");
    std::fs::write(folder.join("zz.panel.json"), serde_json::to_string(&extra).unwrap()).unwrap();
    s.send(r#"{"x": 1}"#);
    assert_eq!(s.stored().len(), MAX_VALUE_PANELS);
}

#[test]
fn values_go_with_their_log_rows() {
    let s = Setup::new();
    let panel = s.panel("orders", body_path("$.total"));
    s.send(r#"{"total": 1}"#);
    pause();
    s.send(r#"{"total": 2}"#);
    assert_eq!(s.numbers(&panel).len(), 2);
    s.log.prune(HOUR, u64::MAX).unwrap();
    assert_eq!(s.numbers(&panel).len(), 2);
    std::thread::sleep(std::time::Duration::from_millis(60));
    s.send(r#"{"total": 3}"#);
    s.log.flush();
    s.log.prune(50, u64::MAX).unwrap();
    assert_eq!(s.numbers(&panel), [3.]);
    s.log.clear().unwrap();
    let series = s.series(&panel);
    assert_eq!((series.responses, series.since_ms), (0, None));
    assert!(s.stored().is_empty());
    // By size: the oldest rows go, and their values with them.
    s.send(r#"{"total": 4}"#);
    s.log.flush();
    s.log.prune(HOUR, 1).unwrap();
    assert!(s.stored().is_empty());
}

#[test]
fn buckets_are_aggregated_and_compared_with_the_one_before() {
    let s = Setup::new();
    let rule = |aggregate| ValueRule { aggregate, ..body_path("$.total") };
    let panel = s.panel("orders", rule(Aggregate::Last));
    for n in [10, 30, 20, 7, 5] {
        s.send(&format!("{{\"total\": {n}}}"));
    }
    s.series(&panel);
    // Moves the readings to known times: three in one hour, two in the next.
    let connection = Connection::open(s.f.dir.join("log.sqlite")).unwrap();
    for (row, at) in [100, 200, 300, HOUR + 1, HOUR + 2].into_iter().enumerate() {
        connection.execute("UPDATE value_reading SET at_ms = ?1 WHERE log_id = ?2", rusqlite::params![at as i64, row as i64 + 1]).unwrap();
    }
    for (aggregate, expected) in [(Aggregate::Last, [20., 5.]), (Aggregate::Avg, [20., 6.]), (Aggregate::Min, [10., 5.]), (Aggregate::Max, [30., 7.]), (Aggregate::Sum, [60., 12.])] {
        let found = panel_series(&s.f.ws, &s.log, &panel.0, &value_panel(rule(aggregate)), (0, 2 * HOUR), HOUR).unwrap();
        assert_eq!(found.points.iter().map(|p| (p.at_ms, p.y)).collect::<Vec<_>>(), [(0, expected[0]), (HOUR, expected[1])], "{aggregate:?}");
        assert_eq!((found.latest(), found.change()), (Some(expected[1]), Some(expected[1] - expected[0])));
    }
    let own = ValueRule { bucket_minutes: Some(120), ..rule(Aggregate::Sum) };
    let found = panel_series(&s.f.ws, &s.log, &panel.0, &value_panel(own), (0, 2 * HOUR), HOUR).unwrap();
    assert_eq!((found.points.len(), found.latest(), found.change(), found.step_ms), (1, Some(72.), None, 2 * HOUR));
}

#[test]
fn a_value_panel_sends_nothing_by_itself() {
    let s = Setup::new();
    let id = PanelRef::new("shop", "bad").unwrap();
    let good = value_panel(body_path("$.total"));
    for bad in [
        Panel { refresh_minutes: Some(5), ..good.clone() },
        value_panel(body_path("$[")),
        value_panel(body_path("")),
        value_panel(ValueRule { bucket_minutes: Some(0), ..body_path("$.a") }),
        value_panel(ValueRule { unit: "x".repeat(40), ..body_path("$.a") }),
    ] {
        assert!(save_panel(&s.f.ws, &id, &bad).is_err(), "{bad:?}");
    }
    // Panels from before keep their file as it was, and with it their approval.
    let old = serde_json::to_string(&Panel::default()).unwrap();
    assert!(!old.contains("response_value"), "{old}");
}

#[test]
fn the_preview_says_what_a_path_finds() {
    let body = r#"{"total": "12.5", "list": [1, 2], "name": "ada", "token": "{{token}}"}"#;
    let headers = [("X-Count".to_string(), "8".to_string())];
    let json: Value = serde_json::from_str(body).unwrap();
    let of = |path: &str| preview(&body_path(path), &headers, Some(&json));
    assert_eq!(of("$.total"), Ok(12.5));
    assert!(of("$.list[*]").unwrap_err().contains("2 values"));
    assert!(of("$.nope").unwrap_err().contains("nothing"));
    assert!(of("$.name").unwrap_err().contains("number"));
    assert!(of("$.token").unwrap_err().contains("secret"));
    assert!(of("$[").is_err());
    let header = ValueRule { source: ValueSource::Header, path: "x-count".into(), ..Default::default() };
    assert_eq!(preview(&header, &headers, None), Ok(8.));
}

fn agent_panel(extra: Value) -> Value {
    let mut args = json!({"collection": "shop", "name": "orders", "request": "shop/stats", "environment": "dev", "response_value": {"path": "$.total", "unit": "orders", "aggregate": "last", "bucket_minutes": 60}});
    for (key, value) in extra.as_object().unwrap() {
        args[key] = value.clone();
    }
    args
}

#[test]
fn an_agent_saves_a_value_panel_and_reads_bucketed_numbers() {
    let s = Setup::new();
    s.secret("pin", "482913");
    let mcp = s.tools(Caller::Mcp);
    let saved = run(&mcp, "save_dashboard_panel", agent_panel(json!({})));
    assert_eq!((saved["needs_approval"].as_bool(), saved["panel"]["chart"].as_str()), (Some(false), Some("line")), "it sends nothing: {saved}");
    let shown = waiting_value_panel(&s.f.ws, &PanelRef::new("shop", "orders").unwrap()).unwrap().unwrap();
    confirm_shown_value_panel(&s.f.ws, &shown).unwrap();
    s.send(r#"{"total": 3}"#);
    s.send(r#"{"total": 482913}"#);
    s.send(r#"{"total": "many"}"#);
    let data = run(&mcp, "read_panel_data", json!({"collection": "shop", "name": "orders"}));
    assert_eq!((data["points"][0]["y"].as_f64(), data["points"].as_array().unwrap().len()), (Some(3.), 1), "{data}");
    assert_eq!((data["responses"].as_u64(), data["without_value"].as_u64(), data["hidden"].as_u64()), (Some(3), Some(1), Some(1)));
    assert!(!data.to_string().contains("482913"));
    let listed = run(&mcp, "list_dashboard_panels", json!({}));
    assert_eq!(listed["panels"][0]["response_value"]["unit"], "orders");
}

#[test]
fn an_agent_gets_no_numbers_of_an_environment_closed_to_it() {
    let s = Setup::new();
    s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Deny), ..Default::default() }).unwrap();
    let mcp = s.tools(Caller::Mcp);
    assert!(run_error(&mcp, "save_dashboard_panel", agent_panel(json!({}))).contains("policy"));
    assert!(run_error(&mcp, "save_dashboard_panel", agent_panel(json!({"environment": null}))).contains("policy"), "any environment includes that one");
    let chat = s.tools(Caller::Chat);
    for bad in [json!({"refresh_minutes": 5}), json!({"extract": {"value": "$.total"}}), json!({"response_value": {"path": "$.a", "source": "cookie"}}), json!({"response_value": {"path": "$.a", "formula": "x*2"}}), json!({"response_value": null})] {
        run_error(&chat, "save_dashboard_panel", agent_panel(bad));
    }
}

#[test]
fn reports_hold_the_bucketed_numbers() {
    let s = Setup::new();
    s.secret("pin", "482913");
    let rule = ValueRule { aggregate: Aggregate::Sum, unit: "<b>|pcs".into(), ..body_path("$.total") };
    s.panel("orders", rule);
    for body in [r#"{"total": -2.5, "text": "private-remark"}"#, r#"{"total": 482913}"#] {
        s.send(body);
    }
    let filter = LogFilter { from_ms: Some(now_ms() - HOUR), to_ms: Some(now_ms() + 1), ..Default::default() };
    s.log.flush();
    let values = value_reports(&s.f.ws, &s.log, &filter, HOUR).unwrap();
    let text = csv(&s.log, &filter, &values).unwrap();
    assert!(text.contains("panel,request,environment,source,path,aggregation,unit,bucket_start_utc,value\r\n"), "{text}");
    assert!(text.lines().last().unwrap().starts_with("Orders,shop/stats,,body,$.total,sum,<b>|pcs,") && text.trim_end().ends_with(",-2.5"), "{text}");
    let numbers = summary(&s.log, &filter, values).unwrap();
    let (md, page) = (markdown(&numbers, "today"), html(&numbers, "today"));
    assert!(md.contains("## Values from responses") && md.contains("| -2.5 |"), "{md}");
    assert!(page.contains("<td>-2.5</td>") && !page.contains("<b>"), "{page}");
    for report in [&text, &md, &page] {
        assert!(!report.contains("482913") && !report.contains("private-remark"), "{report}");
    }
    let other = LogFilter { collection: Some("other".into()), ..filter };
    assert!(value_reports(&s.f.ws, &s.log, &other, HOUR).unwrap().is_empty());
}
