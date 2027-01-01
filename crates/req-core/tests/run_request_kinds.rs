//! Collection runs over everything that is not a plain request: GraphQL bodies, WebSockets, event
//! streams and OAuth 2 tokens. What a run captured stays hidden in all of their answers.

mod common;

use common::{Fixture, TOKEN, contains, path};
use req_core::caller_policy::Caller;
use req_core::collection_runner::{RunOptions, plan_run, run_collection};
use req_core::environment_store::EnvVar;
use req_core::oauth2_flow::OAuthScope;
use req_core::oauth2_settings::{OAuthGrant, OAuthSettings};
use req_core::oauth2_token_log::TOKEN_REQUEST;
use req_core::request_assertions::Assertion;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::run_report::{RunOutcome, RunReport, save_report};
use req_core::run_report_export::{ReportFormat, export_report};
use req_core::send_gateway::SendContext;
use req_core::websocket_request::WebSocketDoc;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SESSION: &str = "graph-session-8c1f27";
const CLIENT_SECRET: &str = "client-secret-77aa";

/// One request as it came in: path, `Authorization`, body.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

fn read_request(stream: &mut TcpStream) -> (String, String, String) {
    let (mut text, mut chunk) = (String::new(), [0u8; 8192]);
    loop {
        let read = stream.read(&mut chunk).unwrap_or(0);
        text.push_str(&String::from_utf8_lossy(&chunk[..read]));
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            if read == 0 {
                return Default::default();
            }
            continue;
        };
        let header = |name: &str| head.lines().find_map(|line| line.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string())).unwrap_or_default();
        if read == 0 || body.len() >= header("content-length").parse().unwrap_or(0) {
            return (head.split(' ').nth(1).unwrap_or_default().to_string(), header("authorization"), body.to_string());
        }
    }
}

/// `/graphql` issues and echoes the session, `/events` never ends, `/token` renews (`renew` decides),
/// `/me` echoes the token.
fn server(renew: bool) -> (String, u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    let renewals = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (log, renewals) = (log.clone(), renewals.clone());
            std::thread::spawn(move || {
                let request = read_request(&mut stream);
                log.lock().unwrap().push(request.clone());
                let (path, auth, body) = request;
                if path == "/events" {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: hello\ndata: {{\"session\": \"{SESSION}\"}}\n\n");
                    let _ = write!(stream, "data: second for {TOKEN}\n\ndata: half {}", &SESSION[..12]);
                    // Open until the client leaves.
                    let _ = stream.read(&mut [0u8; 16]);
                    return;
                }
                let (status, answer) = match path.split('?').next().unwrap() {
                    "/graphql" if body.contains("signIn") => (200, json!({"data": {"signIn": {"token": SESSION, "name": "ada"}}})),
                    "/graphql" => (200, json!({"data": {"sent": body}})),
                    "/token" if renew && body.contains("grant_type=refresh_token") && body.contains("refresh-aaaa") => (200, json!({"access_token": format!("renewed-token-{}", renewals.fetch_add(1, Ordering::SeqCst)), "expires_in": 3600})),
                    "/token" if body.contains("client_credentials") => (200, json!({"access_token": "stale-token-000", "refresh_token": "refresh-aaaa", "expires_in": 0})),
                    "/token" => (400, json!({"error": "invalid_grant"})),
                    "/me" => (200, json!({"auth": auth})),
                    _ => (404, json!({})),
                };
                let text = answer.to_string();
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

struct Runs {
    f: Fixture,
    base: String,
    seen: Seen,
    log: Arc<RequestLog>,
    ctx: SendContext,
}

fn runs(renew: bool) -> Runs {
    let (base, port, seen) = server(renew);
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&f.data_dir.join("monitor.sqlite")).unwrap());
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    ctx.log = Some(log.clone());
    Runs { f, base, seen, log, ctx }
}

impl Runs {
    fn save(&self, name: &str, doc: &RequestDoc) {
        self.f.ws.write_request(&path(&format!("shop/flow/{name}")), doc).unwrap();
    }

    fn go(&self, caller: Caller) -> RunReport {
        let target = path("shop/flow");
        let options = RunOptions { environment: Some("dev".into()), ..Default::default() };
        let report = run_collection(&self.ctx, &target, &plan_run(&self.f.ws, &target).unwrap(), &options, caller, |_| {}).unwrap();
        save_report(&self.f.ws, &report).unwrap();
        for format in [ReportFormat::Json, ReportFormat::Junit] {
            std::fs::write(self.f.dir.join(format!("report.{}", format.extension())), export_report(&report, format).unwrap()).unwrap();
        }
        report
    }

    fn paths_seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|(path, ..)| path.clone()).collect()
    }

    /// Rows of the log, oldest first, as text.
    fn rows(&self) -> Vec<(String, String)> {
        self.log.flush();
        let mut rows = self.log.query(&LogFilter::default(), 100, 0).unwrap();
        rows.sort_by_key(|row| row.id);
        rows.iter().map(|row| (row.item_path.clone().unwrap_or_default(), format!("{:?}", self.log.detail(row.id).unwrap()))).collect()
    }

    /// Reads every file of the fixture: workspace, vault, log, reports.
    fn assert_nowhere(&self, secrets: &[&str]) {
        fn walk(dir: &std::path::Path, secrets: &[&str]) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                if entry.path().is_dir() {
                    walk(&entry.path(), secrets);
                } else if let Ok(bytes) = std::fs::read(entry.path()) {
                    secrets.iter().for_each(|secret| assert!(!contains(&bytes, secret), "{secret} in {}", entry.path().display()));
                }
            }
        }
        self.log.flush();
        walk(&self.f.dir, secrets);
    }
}

fn graphql(query: &str, variables: &str) -> RequestDoc {
    RequestDoc { method: "POST".into(), url: "{{base}}/graphql".into(), body: RequestBody::Graphql { query: query.into(), variables: variables.into(), operation_name: String::new() }, ..Default::default() }
}

fn captures(at: &str) -> Vec<Capture> {
    vec![Capture { path: at.into(), into: "session".into(), scope: CaptureScope::Run, ..Default::default() }]
}

fn check(assertion: Value) -> Vec<Assertion> {
    vec![serde_json::from_value(assertion).unwrap()]
}

#[test]
fn graphql_requests_capture_and_assert_and_websockets_are_left_out() {
    let r = runs(false);
    r.save("1 sign in", &RequestDoc { captures: captures("$.data.signIn.token"), assertions: check(json!({"subject": "body", "path": "$.data.signIn.name", "operator": "equals", "expected": "ada"})), ..graphql("mutation { signIn { token name } }", "{\"key\": \"{{token}}\"}") });
    r.save("2 use", &RequestDoc { assertions: check(json!({"subject": "body", "path": "$.data.sent", "operator": "contains", "expected": "{{session}}"})), ..graphql("query { me }", "{\"session\": \"{{session}}\"}") });
    r.f.ws.write_websocket(&path("shop/flow/3 live"), &WebSocketDoc { url: "{{base}}/ws".into(), ..Default::default() }).unwrap();

    let report = r.go(Caller::Chat);
    assert!(report.is_success() && report.results.len() == 2, "{report:?}");
    assert_eq!(r.paths_seen(), ["/graphql", "/graphql"], "the WebSocket is no part of a run");
    let sent: Value = serde_json::from_str(&r.seen.lock().unwrap()[1].2).unwrap();
    assert_eq!(sent, json!({"query": "query { me }", "variables": {"session": SESSION}}));
    // The captured value comes back inside the second answer.
    let rows = r.rows();
    assert!(rows[1].1.contains("{{session}}") && rows[0].1.contains("{{token}}"), "{rows:?}");
    r.assert_nowhere(&[SESSION, TOKEN]);

    let only_socket = plan_run(&r.f.ws, &path("shop/flow/3 live")).err().unwrap().to_string();
    assert!(only_socket.contains("not found"), "{only_socket}");
}

#[test]
fn an_endless_event_stream_is_read_for_its_time_and_then_judged() {
    let r = runs(false);
    let mut stream = RequestDoc { url: "{{base}}/events".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() };
    stream.settings.timeout_seconds = Some(1);
    stream.captures = vec![Capture { regex: "\"session\": \"([^\"]+)\"".into(), ..captures("").remove(0) }];
    stream.assertions = check(json!({"subject": "body", "operator": "contains", "expected": "second for {{token}}"}));
    r.save("1 events", &stream);
    r.save("2 use", &graphql("query { me }", "{\"session\": \"{{session}}\"}"));
    let started = Instant::now();
    let report = r.go(Caller::Chat);
    assert!(started.elapsed() < Duration::from_secs(8));
    assert!(report.is_success(), "{report:?}");
    assert!(r.seen.lock().unwrap()[1].2.contains(SESSION), "the event's value was captured");
    let row = &r.rows()[0].1;
    assert!(row.contains("{{session}}") && row.contains("second for {{token}}") && row.contains("had not ended"), "{row}");
    // The event that was cut off could show half a secret.
    assert!(!row.contains("half") && !row.contains(&SESSION[..12]), "{row}");
    r.assert_nowhere(&[SESSION, TOKEN]);
}

#[test]
fn stopping_a_run_ends_the_stream_it_is_reading() {
    let mut r = runs(false);
    r.save("1 events", &RequestDoc { url: "{{base}}/events".into(), ..Default::default() });
    r.save("2 never", &graphql("query { me }", ""));
    let cancel = Arc::new(AtomicBool::new(false));
    r.ctx.cancel = Some(cancel.clone());
    let started = Instant::now();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        cancel.store(true, Ordering::SeqCst);
    });
    let report = r.go(Caller::User);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert_eq!((report.results.len(), report.stopped.as_deref(), r.paths_seen().len()), (1, Some("cancelled"), 1));
}

/// Environment `dev` with OAuth 2 settings and, when asked, an expired token.
fn oauth(r: &Runs, sign_in: bool) -> OAuthScope {
    let mut settings = OAuthSettings::default();
    (settings.grant, settings.token_url, settings.client_id, settings.client_secret) = (OAuthGrant::ClientCredentials, format!("{}/token?tenant=hidden-tenant", r.base), "app-1".into(), CLIENT_SECRET.into());
    r.f.trusted("shop").set_oauth("dev", settings).unwrap();
    let mut scope = OAuthScope::new(r.f.ws.clone(), "shop", "dev");
    scope.log = Some(r.log.clone());
    if sign_in {
        scope.client_credentials(Default::default()).unwrap();
        r.seen.lock().unwrap().clear();
    }
    let me = RequestDoc { url: "{{base}}/me".into(), auth: AuthConfig::Oauth2, assertions: check(json!({"subject": "body", "path": "$.auth", "operator": "equals", "expected": "Bearer {{oauth_access_token}}"})), ..Default::default() };
    r.save("1 me", &me);
    r.save("2 me again", &me);
    r.save("3 open", &RequestDoc { url: "{{base}}/graphql".into(), ..Default::default() });
    scope
}

#[test]
fn an_expired_token_is_renewed_once_without_a_browser() {
    let r = runs(true);
    oauth(&r, true);
    let report = r.go(Caller::Chat);
    assert!(report.is_success(), "{report:?}");
    assert_eq!(r.paths_seen(), ["/token?tenant=hidden-tenant", "/me", "/me", "/graphql"]);
    assert_eq!(r.seen.lock().unwrap()[1].1, "Bearer renewed-token-0");
    // Every token request has a row: the user's click, then the one of the run.
    let token_rows: Vec<String> = r.rows().into_iter().map(|(_, row)| row).filter(|row| row.contains(TOKEN_REQUEST)).collect();
    assert_eq!(token_rows.len(), 2, "{token_rows:?}");
    assert!(token_rows[0].contains("caller: \"user\"") && token_rows[1].contains("caller: \"chat\"") && token_rows[1].contains(&report.id));
    assert!(token_rows.iter().all(|row| row.contains("host: \"127.0.0.1\"") && row.contains("status: Some(200)") && !row.contains("hidden-tenant")), "{token_rows:?}");
    r.assert_nowhere(&["stale-token-000", "renewed-token-0", "refresh-aaaa", CLIENT_SECRET, "hidden-tenant"]);
}

#[test]
fn a_token_that_cannot_be_had_is_an_error_of_its_requests_only() {
    // The refresh is refused.
    let r = runs(false);
    oauth(&r, true);
    let report = r.go(Caller::User);
    let outcomes: Vec<RunOutcome> = report.results.iter().map(|result| result.outcome).collect();
    assert_eq!(outcomes, [RunOutcome::Error, RunOutcome::Error, RunOutcome::Passed]);
    let error = report.results[0].error.clone().unwrap();
    assert!(error.contains("has expired and could not be renewed") && error.contains("invalid_grant"), "{error}");
    assert!(!r.paths_seen().contains(&"/me".to_string()));
    assert!(r.rows().iter().any(|(_, row)| row.contains(TOKEN_REQUEST) && row.contains("http_error")));

    // Nobody signed in yet: nothing is asked for.
    let r = runs(true);
    let scope = oauth(&r, false);
    let error = r.go(Caller::Schedule).results[0].error.clone().unwrap();
    assert!(error.contains("there is no OAuth 2 token for environment \"dev\""), "{error}");
    assert_eq!(r.paths_seen(), ["/graphql"]);

    // Expired, and other settings ended the old sign-in: its refresh token goes nowhere.
    scope.client_credentials(Default::default()).unwrap();
    let mut trusted = r.f.trusted("shop");
    let mut settings = trusted.oauth("dev");
    settings.client_id = "app-2".into();
    trusted.set_oauth("dev", settings).unwrap();
    assert!(!trusted.oauth("dev").can_refresh());
}

#[test]
fn a_token_still_valid_is_used_as_it_is() {
    let r = runs(true);
    oauth(&r, false);
    let store = r.f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new("oauth_access_token", "valid-token-555"));
    store.save(&dev).unwrap();
    assert!(r.go(Caller::Schedule).is_success());
    assert_eq!(r.paths_seen(), ["/me", "/me", "/graphql"]);
    r.assert_nowhere(&["valid-token-555"]);
}
