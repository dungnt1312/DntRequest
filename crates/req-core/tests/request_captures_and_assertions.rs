//! Captures and assertions through the gateway, against a local server: where values end up, what is
//! hidden, and what the checks say.

mod common;

use common::{Fixture, contains, path, run, run_error};
use req_core::agent_tool_gate::check_arguments;
use req_core::api_tool_registry::ToolContext;
use req_core::capture_approvals::confirm_captures;
use req_core::caller_policy::Caller;
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::environment_store::EnvVar;
use req_core::mcp_server::handle_mcp_message;
use req_core::request_assertions::{Assertion, AssertionOperator, AssertionResult, AssertionSubject};
use req_core::request_captures::{Capture, CaptureScope, CaptureSource};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{QuestionPurpose, SendContext, SendOutcome, send, send_saved};
use req_core::send_record::MaskedSendRecord;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// `/login?<token>` answers with the token in body, header and cookie; anything else echoes the
/// `X-Key` header.
fn server() -> (String, u16) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let header = |k: &str, v: String| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
            let key = request.headers().iter().find(|h| h.field.equiv("X-Key")).map(|h| h.value.to_string()).unwrap_or_default();
            let _ = match request.url().strip_prefix("/login?").map(|token| token.trim_end_matches('=').to_string()) {
                Some(token) => {
                    let body = json!({"data": {"token": token, "id": 73125, "ok": true, "tags": ["a", "b"]}, "user": "ada"}).to_string();
                    let response = tiny_http::Response::from_string(body);
                    request.respond(response.with_header(header("Authorization", format!("Bearer H-{token}"))).with_header(header("Set-Cookie", format!("sid=C-{token}; Path=/"))))
                }
                None => request.respond(tiny_http::Response::from_string(json!({"key": key}).to_string())),
            };
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

struct Setup {
    f: Fixture,
    base: String,
    log: Arc<RequestLog>,
}

const FIRST: &str = "sess-1111-aaaa-2222";
const SECOND: &str = "sess-3333-bbbb-4444";

fn setup() -> Setup {
    let (base, port) = server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    Setup { f, base, log }
}

fn body(json_path: &str, into: &str) -> Capture {
    Capture { path: json_path.into(), into: into.into(), ..Default::default() }
}

fn check(subject: AssertionSubject, at: &str, operator: AssertionOperator, expected: &str) -> Assertion {
    Assertion { subject, path: at.into(), operator, expected: expected.into(), enabled: true }
}

impl Setup {
    fn send(&self, doc: &RequestDoc, caller: Caller) -> (SendOutcome, MaskedSendRecord) {
        // What waits for a yes has tests of its own (`secret_integrity`).
        confirm_captures(&self.f.ws, &path("shop/login"), doc, &[]).unwrap();
        let mut ctx = SendContext::new(self.f.ws.clone(), Arc::new(|_| false));
        ctx.log = Some(self.log.clone());
        let outcome = send_saved(&ctx, &path("shop/login"), doc, Some("dev"), caller);
        let record = outcome.record().clone();
        (outcome, record)
    }

    fn value(&self, name: &str) -> Option<EnvVar> {
        self.f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == name)
    }

    fn tools(&self, answer: bool) -> (ToolContext, Arc<Mutex<Vec<QuestionPurpose>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let mut ctx = self.f.context(Caller::Mcp);
        ctx.log = Some(self.log.clone());
        ctx.confirm_send = Arc::new(move |q| {
            seen.lock().unwrap().push(q.purpose.clone());
            q.purpose == QuestionPurpose::Send || answer
        });
        (ctx, asked)
    }
}

fn mcp(ctx: &ToolContext, tool: &str, args: Value) -> String {
    handle_mcp_message(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}), ctx).unwrap().to_string()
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

fn verdicts(record: &MaskedSendRecord) -> Vec<bool> {
    record.tests.iter().map(|t| t.passed).collect()
}

#[test]
fn a_captured_token_is_a_secret_and_hidden_in_its_own_answer() {
    let s = setup();
    let mut doc = RequestDoc { url: format!("{}/login?{FIRST}", s.base), ..Default::default() };
    doc.captures = vec![
        body("$.data.token", "session"),
        body("$.data.id", "user_id"),
        Capture { from: CaptureSource::Header, path: "authorization".into(), into: "from_header".into(), ..Default::default() },
        Capture { from: CaptureSource::Cookie, path: "sid".into(), into: "from_cookie".into(), ..Default::default() },
        Capture { regex: "\"user\":\"(\\w+)\"".into(), scope: CaptureScope::Run, ..body("", "name") },
    ];
    let (outcome, record) = s.send(&doc, Caller::Chat);
    let SendOutcome::Sent { response, .. } = &outcome else { panic!("{outcome:?}") };
    assert!(response.body_text().unwrap().contains(FIRST), "the user's screen shows the answer");
    let errors: Vec<_> = record.captures.iter().map(|c| c.error.clone()).collect();
    assert_eq!(errors, [None, None, None, None, None]);
    let notes: Vec<bool> = record.captures.iter().map(|c| c.note.is_some()).collect();
    assert_eq!(notes, [false, false, false, false, true], "ada is too short to hide");
    let shown = record.response_body.clone().unwrap();
    assert!(shown.contains("\"token\":\"{{session}}\"") && shown.contains("\"id\":{{user_id}}"), "{shown}");
    assert!(!format!("{record:?}").contains(FIRST), "the URL too: {record:?}");
    for (name, value) in [("session", FIRST.to_string()), ("user_id", "73125".into()), ("from_header", format!("H-{FIRST}")), ("from_cookie", format!("C-{FIRST}"))] {
        let var = s.value(name).unwrap();
        assert_eq!((var.secret, var.value), (true, value), "{name}");
    }
    s.log.flush();
    assert_nowhere(&s.f.dir, FIRST);
    // From now on it is a secret like any other, also in what an agent writes.
    assert_eq!(workspace_secrets(&s.f.ws).unwrap().mask(&format!("see {FIRST}")), "see {{session}}");
    assert!(check_arguments(&s.f.context(Caller::Chat), &json!({"q": FIRST})).is_err());
    let used = RequestDoc { url: format!("{}/me", s.base), headers: vec![KeyValue::new("X-Key", "{{session}}")], ..Default::default() };
    let (outcome, record) = s.send(&used, Caller::User);
    let SendOutcome::Sent { response, .. } = &outcome else { panic!("{outcome:?}") };
    assert!(response.body_text().unwrap().contains(FIRST));
    assert_eq!(record.response_body.as_deref(), Some("{\"key\":\"{{session}}\"}"));
}

#[test]
fn an_agent_replaces_a_secret_only_with_the_users_yes() {
    let s = setup();
    for (answer, sent, kept) in [(false, SECOND, common::TOKEN), (true, FIRST, FIRST)] {
        let (ctx, asked) = s.tools(answer);
        run(&ctx, "save_request", json!({"path": "shop/login", "request": {"url": format!("{}/login?{sent}", s.base), "captures": [{"from": "body", "path": "$.data.token", "into": "token"}]}}));
        confirm_captures(&s.f.ws, &path("shop/login"), &s.f.ws.read_request(&path("shop/login")).unwrap(), &[]).unwrap();
        let out = mcp(&ctx, "send_request", json!({"path": "shop/login", "environment": "dev"}));
        assert!(!out.contains(sent), "{out}");
        assert_eq!(out.contains("did not confirm"), !answer, "{out}");
        assert!(asked.lock().unwrap().contains(&QuestionPurpose::ReplaceSecret { name: "token".into() }));
        assert_eq!(s.value("token").unwrap().value, kept);
    }
    // The user is never asked, and written out by an agent the value is a guess by now.
    let mut doc = s.f.ws.read_request(&path("shop/login")).unwrap();
    let ctx = SendContext::new(s.f.ws.clone(), Arc::new(|_| false));
    assert!(matches!(send(&ctx, &doc, Some("shop"), Some("dev"), Caller::Chat), SendOutcome::Denied { .. }));
    // Nor does the path of a saved request help a text that is not the saved one.
    let changed = RequestDoc { docs: "changed".into(), ..doc.clone() };
    assert!(matches!(s.send(&changed, Caller::Chat).0, SendOutcome::Denied { .. }));
    doc.params = vec![KeyValue::new(SECOND, "")];
    assert_eq!(s.send(&doc, Caller::User).1.captures[0].error, None);
    assert_eq!(s.value("token").unwrap().value, SECOND);
}

#[test]
fn a_field_captured_once_stays_hidden_without_the_capture() {
    let s = setup();
    let url = |token: &str| format!("{}/login?{token}", s.base);
    let doc = RequestDoc { url: url(FIRST), captures: vec![body("$.data.token", "session"), Capture { scope: CaptureScope::Run, ..body("$.user", "who") }], ..Default::default() };
    s.send(&doc, Caller::User);
    let (ctx, _) = s.tools(true);
    // Another value, sent inline by an agent that says nothing about a capture.
    let out = mcp(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": url(SECOND)}}));
    assert!(out.contains("{{session}}"), "{out}");
    assert_eq!(s.value("session").unwrap().value, FIRST, "hidden, not stored");
    // An agent's pattern cannot tell what the field looks like: it sees the name.
    for (regex, matches) in [("^sess", false), ("^x", false), ("^(.+)$", true)] {
        let request = json!({"url": url(SECOND), "captures": [{"from": "body", "path": "$.data.token", "regex": regex, "into": "probe", "scope": "run"}],
            "assertions": [{"subject": "body", "path": "$.data.token", "operator": "matches", "expected": regex}]});
        let out: Value = serde_json::from_str(&mcp(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": request}))).unwrap();
        let out: Value = serde_json::from_str(out["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!((out["captures"][0]["error"].is_null(), out["tests"][0]["passed"].as_bool().unwrap()), (matches, matches), "{regex}: {out}");
        assert!(!out.to_string().contains("3333"), "{out}");
    }
    // The user ends it by deleting the variable.
    let environments = s.f.environments("shop");
    let mut environment = environments.load("dev").unwrap();
    environment.variables.retain(|v| v.key != "session");
    environments.save(&environment).unwrap();
    let (_, record) = s.send(&RequestDoc { url: url("sess-5555-cccc-6666"), ..Default::default() }, Caller::User);
    assert!(record.response_body.unwrap().contains("sess-5555"));
}

#[test]
fn assertions_say_what_was_expected_and_never_a_secret() {
    use AssertionOperator::*;
    use AssertionSubject::*;
    let s = setup();
    let mut doc = RequestDoc { url: format!("{}/login?{FIRST}", s.base), captures: vec![body("$.data.token", "session")], ..Default::default() };
    let cases = [
        (check(Status, "", Equals, "200"), true),
        (check(Status, "", LessThan, "200"), false),
        (check(Body, "$.data.id", Equals, "73125"), true),
        (check(Body, "$.data.id", GreaterThan, "73124.5"), true),
        (check(Body, "$.data.id", IsType, "integer"), true),
        (check(Body, "$.data.ok", Equals, "true"), true),
        (check(Body, "$.data.tags", Contains, "b"), true),
        (check(Body, "$.data.tags", Equals, "[ \"a\", \"b\" ]"), true),
        (check(Body, "$.data.missing", Exists, ""), false),
        (check(Body, "$.data.missing", NotEquals, "x"), true),
        (check(Body, "$.data.missing", Equals, "x"), false),
        (check(Body, "$.user", Matches, "^a.a$"), true),
        (check(Body, "", Contains, "\"user\":\"ada\""), true),
        (check(Header, "content-type", Contains, "text"), true),
        (check(Header, "authorization", Exists, ""), true),
        (check(Header, "authorization", Matches, "sess"), false),
        (check(Time, "", LessThan, "20000"), true),
        (check(Size, "", GreaterThan, "10"), true),
        (check(Body, "$.user", LessThan, "5"), false),
        (check(Body, "$.data.token", Equals, "{{token}}"), false),
        (check(Body, "$.data.token", Equals, FIRST), true),
        (check(Body, "$.data.token", Matches, "^sess"), false),
    ];
    doc.assertions = cases.iter().map(|(a, _)| a.clone()).collect();
    let (_, record) = s.send(&doc, Caller::User);
    for ((_, wanted), result) in cases.iter().zip(&record.tests) {
        assert_eq!(result.passed, *wanted, "{result:?}");
    }
    assert_eq!(record.tests[8].actual, None);
    assert!(record.tests[18].error.as_ref().unwrap().contains("not a number"), "{:?}", record.tests[18]);
    let secret = &record.tests[19];
    assert_eq!((secret.expected.as_str(), secret.actual.as_deref()), ("{{token}}", Some("{{session}}")));
    assert_eq!(record.tests[15].actual.as_deref(), Some("<redacted>"));
    assert!(!format!("{:?}", record.tests).contains("sess-"), "{:?}", record.tests);
    // Compared by name while the value is in the environment.
    doc.assertions = vec![check(Body, "$.data.token", Equals, "{{session}}"), Assertion { enabled: false, ..check(Status, "", Equals, "1") }];
    assert_eq!(verdicts(&s.send(&doc, Caller::User).1), [true]);
    s.log.flush();
    let rows = s.log.query(&LogFilter::default(), 5, 0).unwrap();
    assert_eq!((rows[1].tests_passed, rows[1].tests_failed), (15, 7));
    let stored: Vec<AssertionResult> = s.log.detail(rows[1].id).unwrap().unwrap().tests;
    assert_eq!(stored, record.tests);
    assert_nowhere(&s.f.dir, FIRST);
}

#[test]
fn a_bad_rule_is_refused_when_saved_and_never_fails_a_send() {
    let s = setup();
    let ctx = s.f.context(Caller::Chat);
    for (request, why) in [
        (json!({"captures": [{"from": "body", "path": "$[", "into": "x"}]}), "JSONPath"),
        (json!({"captures": [{"from": "body", "regex": "(", "into": "x"}]}), "regex"),
        (json!({"captures": [{"from": "header", "into": "x"}]}), "name of a header"),
        (json!({"captures": [{"from": "body", "into": "{{x}}"}]}), "variable name"),
        (json!({"assertions": [{"subject": "body", "operator": "is_type", "expected": "date"}]}), "unknown type"),
    ] {
        let error = run_error(&ctx, "save_request", json!({"path": "shop/bad", "request": request}));
        assert!(error.contains(why), "{error}");
    }
    let mut doc = RequestDoc { url: format!("{}/login?{FIRST}", s.base), ..Default::default() };
    doc.captures = vec![body("$[", "x"), body("$.nothing", "y"), body("$.data", "z"), body("$.data.ok", "w")];
    doc.assertions = vec![check(AssertionSubject::Body, "$[", AssertionOperator::Exists, ""), check(AssertionSubject::Body, "", AssertionOperator::Matches, "(")];
    let (outcome, record) = s.send(&doc, Caller::User);
    assert!(matches!(outcome, SendOutcome::Sent { .. }));
    assert!(record.captures.iter().all(|c| c.error.is_some()) && record.tests.iter().all(|t| !t.passed && t.error.is_some()), "{record:?}");
    let written: RequestDoc = serde_json::from_value(json!({"assertions": [{"operator": "equals", "expected": 200}]})).unwrap();
    assert_eq!(written.assertions[0].expected, "200");
}

#[test]
fn dynamic_values_fill_in_and_repeat_within_one_request() {
    let s = setup();
    let doc = RequestDoc { url: format!("{}/x", s.base), headers: vec![KeyValue::new("X-Key", "{{$uuid}} {{ $uuid }} {{$timestamp}} {{$isoTimestamp}} {{$randomInt}} {{$randomString}} {{$other}}")], ..Default::default() };
    let sent = |record: MaskedSendRecord| {
        let value: Value = serde_json::from_str(&record.response_body.unwrap()).unwrap();
        value["key"].as_str().unwrap().split(' ').map(String::from).collect::<Vec<_>>()
    };
    let (first, second) = (s.send(&doc, Caller::User).1, s.send(&doc, Caller::User).1);
    assert_eq!(first.unresolved, ["$other"]);
    let (a, b) = (sent(first), sent(second));
    assert_eq!((a[0].len(), &a[0]), (36, &a[1]));
    assert_ne!(a[0], b[0]);
    assert!(a[2].parse::<u64>().unwrap() > 1_700_000_000 && a[3].ends_with('Z') && a[5].len() == 16);
}
