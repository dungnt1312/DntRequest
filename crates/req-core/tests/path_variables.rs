//! Path variables (`/users/:id`) on their way through files, tools, code and the gateway to a real server.

mod common;

use common::{Fixture, TOKEN, contains, echo_server, path, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::code_snippet::{SnippetLanguage, SnippetRequest};
use req_core::environment_store::{EnvVar, VarMap};
use req_core::http_request_sender::resolve_request;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::resolved_url_preview::preview_url;
use req_core::send_gateway::{SendContext, SendOutcome, send};
use req_core::workspace_search::{SearchQuery, search_workspace};
use serde_json::{Value, json};
use std::sync::Arc;

fn row(key: &str, value: &str) -> KeyValue {
    KeyValue::new(key, value)
}

fn doc(url: &str, rows: &[(&str, &str)]) -> RequestDoc {
    RequestDoc { url: url.into(), path_variables: rows.iter().map(|(key, value)| row(key, value)).collect(), ..Default::default() }
}

fn vars(rows: &[(&str, &str)]) -> VarMap {
    rows.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
}

fn sent_url(doc: &RequestDoc, known: &[(&str, &str)]) -> String {
    resolve_request(doc, &vars(known)).unwrap().url
}

fn problem(doc: &RequestDoc, known: &[(&str, &str)]) -> String {
    format!("{:#}", resolve_request(doc, &vars(known)).expect_err(&doc.url))
}

#[test]
fn values_are_filled_in_percent_encoded() {
    let request = doc("{{base}}/users/:id/orders/:orderId", &[("id", "a b/c?d#e%2F\u{e9}"), ("orderId", "{{order}}")]);
    let url = sent_url(&request, &[("base", "http://host:8080/v1"), ("order", "x&/..")]);
    assert_eq!(url, "http://host:8080/v1/users/a%20b%2Fc%3Fd%23e%252F%C3%A9/orders/x%26%2F..");
    // What a variable brings along is no path variable, and neither is a query.
    assert_eq!(sent_url(&doc("{{base}}/x?q=/:id", &[("id", "7")]), &[("base", "http://a.test/:id")]), "http://a.test/:id/x?q=/:id");
    let mut with_params = doc("http://a.test/:id", &[("id", "7")]);
    with_params.params = vec![row("q", ":id")];
    assert_eq!(sent_url(&with_params, &[]), "http://a.test/7?q=%3Aid");
}

#[test]
fn an_empty_value_is_an_error_and_names_the_variable() {
    for (request, wanted) in [
        (doc("http://a.test/:id", &[]), ":id"),
        (doc("http://a.test/:id", &[("id", "  ")]), ":id"),
        (doc("http://a.test/:id", &[("id", "{{empty}}")]), ":id"),
        (doc("http://a.test/:id/:other", &[("other", "")]), ":id, :other"),
    ] {
        let error = problem(&request, &[("empty", "")]);
        assert!(error.contains("no value for the path variable") && error.contains(wanted), "{error}");
    }
}

#[test]
fn a_value_changes_neither_the_path_around_it_nor_the_server() {
    for value in [".", ".."] {
        assert!(problem(&doc("http://a.test/users/:id/x", &[("id", value)]), &[]).contains("cannot be"), "{value}");
    }
    // `{{scheme}}` leaves the first segment to be the host.
    for (url, scheme) in [("{{scheme}}/:host/x", "http:/"), ("http:///:host/x", ""), ("{{scheme}}/:host/x", "")] {
        let error = problem(&doc(url, &[("host", "evil.test")]), &[("scheme", scheme)]);
        assert!(error.contains("server"), "{url}: {error}");
    }
}

#[test]
fn files_carry_the_rows_of_their_url_only() {
    let f = Fixture::new();
    let written = doc("{{base}}/:id", &[("id", "7")]);
    f.ws.write_request(&path("shop/get"), &written).unwrap();
    assert_eq!(f.ws.read_request(&path("shop/get")).unwrap(), written);
    let json: Value = serde_json::from_str(&f.file("shop/get.req.json")).unwrap();
    assert_eq!(json["path_variables"], json!([{"key": "id", "value": "7", "enabled": true}]));
    f.ws.write_request(&path("shop/plain"), &doc("{{base}}/x", &[])).unwrap();
    assert!(!f.file("shop/plain.req.json").contains("path_variables"), "old files stay as they are");
    // Written by hand: the names are there to be filled in.
    std::fs::write(f.ws.root().join("shop/hand.req.json"), r#"{"url": "/:a/:b", "path_variables": [{"key": "b", "value": "2"}, {"key": "old", "value": "3"}]}"#).unwrap();
    assert_eq!(f.ws.read_request(&path("shop/hand")).unwrap().path_variables, [row("a", ""), row("b", "2")]);
    let query = SearchQuery { text: "id=7".into(), ..Default::default() };
    assert_eq!(search_workspace(&f.ws, &query).unwrap().len(), 1);
}

#[test]
fn the_preview_shows_values_and_leaves_what_is_missing() {
    let request = doc("{{base}}/:id/:token/:gap", &[("id", "a {{n}}"), ("token", "{{token}}")]);
    assert_eq!(preview_url(&request, &vars(&[("base", "http://a.test"), ("n", "1/2")])), "http://a.test/a%201%2F2/{{token}}/:gap");
}

struct Shop {
    f: Fixture,
    log: Arc<RequestLog>,
    base: String,
    seen: common::Seen,
}

fn shop() -> Shop {
    let f = Fixture::new();
    let (base, port, seen) = echo_server();
    f.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&f.data_dir.join("monitor.sqlite")).unwrap());
    Shop { f, log, base, seen }
}

impl Shop {
    fn context(&self, caller: Caller) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), confirm_send: Arc::new(|_| true), ..self.f.context(caller) }
    }

    fn gateway(&self) -> SendContext {
        let mut context = SendContext::new(self.f.ws.clone(), Arc::new(|_| true));
        context.log = Some(self.log.clone());
        context
    }

    fn send(&self, doc: &RequestDoc, caller: Caller) -> SendOutcome {
        send(&self.gateway(), doc, Some("shop"), Some("dev"), caller)
    }

    fn arrived(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|echo| echo.lines().next().unwrap_or_default().to_string()).collect()
    }
}

/// The secret needs encoding, and the server repeats it encoded and plain.
#[test]
fn a_secret_in_the_path_is_hidden_wherever_the_url_goes() {
    const SECRET: &str = "s3cr3t/ value+77";
    const ENCODED: &str = "s3cr3t%2F%20value%2B77";
    let s = shop();
    let store = s.f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new("key", SECRET));
    store.save(&dev).unwrap();
    let request = RequestDoc { headers: vec![row("X-Echo", "{{key}}")], ..doc("{{base}}/keys/:key/x", &[("key", "{{key}}")]) };
    s.f.ws.write_request(&path("shop/key"), &request).unwrap();

    for caller in [Caller::User, Caller::Chat, Caller::Mcp] {
        let outcome = s.send(&request, caller);
        assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
        assert_eq!(outcome.record().url, format!("{}/keys/{{{{key}}}}/x", s.base));
        let record = serde_json::to_string(outcome.record()).unwrap();
        assert!(!record.contains(SECRET) && !record.contains(ENCODED), "{record}");
    }
    assert_eq!(s.arrived(), vec![format!("/keys/{ENCODED}/x"); 3], "the server gets the real value");

    let context = s.context(Caller::Mcp);
    let answers = [
        run(&context, "send_request", json!({"path": "shop/key", "environment": "dev"})),
        run(&context, "read_request", json!({"path": "shop/key"})),
        run(&context, "query_request_log", json!({})),
    ];
    for answer in answers.map(|answer| answer.to_string()) {
        assert!(answer.contains("{{key}}") && !answer.contains(SECRET) && !answer.contains(ENCODED), "{answer}");
    }
    let snippet = SnippetRequest::new(&s.gateway(), Some("shop"), Some(&path("shop/key")), Some("dev"), &request).unwrap();
    for language in SnippetLanguage::ALL {
        let code = snippet.code(language).unwrap();
        assert!(code.contains("/keys/{{key}}/x") && !code.contains("s3cr3t"), "{code}");
    }
    s.log.flush();
    for file in std::fs::read_dir(&s.f.data_dir).unwrap().flatten().filter(|entry| entry.path().is_file()) {
        let bytes = std::fs::read(file.path()).unwrap();
        assert!(!contains(&bytes, SECRET) && !contains(&bytes, ENCODED), "{:?}", file.path());
    }
}

#[test]
fn a_secret_in_the_path_only_goes_to_allowed_hosts() {
    let s = shop();
    let (other, _, seen) = echo_server();
    let store = s.f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    // Too short to be found by its value: only its name says that it travels along.
    dev.variables.push(EnvVar::new("tiny", "q7"));
    store.save(&dev).unwrap();
    for (caller, name) in [Caller::User, Caller::Chat, Caller::Mcp].into_iter().flat_map(|caller| [(caller, "token"), (caller, "tiny")]) {
        let outcome = s.send(&doc(&format!("{other}/:t"), &[("t", &format!("{{{{{name}}}}}"))]), caller);
        assert!(matches!(&outcome, SendOutcome::Blocked { reason, .. } if reason.contains(name)), "{outcome:?}");
    }
    assert!(seen.lock().unwrap().is_empty());
    // A row the URL does not use carries nothing.
    let unused = s.send(&doc(&format!("{other}/x"), &[("t", "{{token}}")]), Caller::User);
    assert!(matches!(unused, SendOutcome::Sent { .. }), "{unused:?}");
}

#[test]
fn a_guess_in_the_path_is_refused() {
    let s = shop();
    let store = s.f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    let visible = |key: &str, value: &str| EnvVar { secret: false, ..EnvVar::new(key, value) };
    dev.variables.extend([EnvVar::new("pin", "kilo7421"), visible("half", "kilo")]);
    store.save(&dev).unwrap();
    for (url, rows) in [("{{base}}/:p", &[("p", "kilo7421")][..]), ("{{base}}/:p", &[("p", "{{half}}7421")]), ("{{base}}/:p", &[("p", TOKEN)])] {
        let outcome = s.send(&doc(url, rows), Caller::Mcp);
        assert!(!matches!(outcome, SendOutcome::Sent { .. }), "{rows:?}: {outcome:?}");
        assert!(!format!("{outcome:?}").contains("{{pin}}"), "{outcome:?}");
    }
    assert!(s.arrived().is_empty());
}

#[test]
fn nothing_is_sent_without_a_value() {
    let s = shop();
    let SendOutcome::Failed { error, .. } = s.send(&doc("{{base}}/:id", &[]), Caller::User) else { panic!("it was sent") };
    assert!(error.contains(":id"), "{error}");
    assert!(s.arrived().is_empty());
}

#[test]
fn agents_read_and_write_path_variables() {
    let s = shop();
    let context = s.context(Caller::Chat);
    let saved = run(&context, "save_request", json!({"path": "shop/get", "request": {"url": "{{base}}/users/:id/:part?x=1", "path_variables": [{"key": "id", "value": "4 2", "description": "the user"}]}}));
    assert_eq!(saved["request"]["path_variables"], json!([{"key": "id", "value": "4 2", "enabled": true, "description": "the user"}, {"key": "part", "value": "", "enabled": true}]));
    assert!(run_error(&context, "send_request", json!({"path": "shop/get", "environment": "dev"})).contains(":part") && s.arrived().is_empty());

    let rows = json!([{"key": "id", "value": "4 2"}, {"key": "part", "value": "{{token}}"}]);
    run(&context, "save_request", json!({"path": "shop/get", "request": {"path_variables": rows}}));
    assert_eq!(run(&context, "read_request", json!({"path": "shop/get"}))["request"]["path_variables"][1]["value"], "{{token}}");
    run(&context, "send_request", json!({"path": "shop/get", "environment": "dev"}));
    assert_eq!(s.arrived(), [format!("/users/4%202/{TOKEN}?x=1")]);

    // Another URL takes its rows along; a name it does not have is a mistake.
    let moved = run(&context, "save_request", json!({"path": "shop/get", "request": {"url": "{{base}}/people/:id"}}));
    assert_eq!(moved["request"]["path_variables"], json!([{"key": "id", "value": "4 2", "enabled": true, "description": "the user"}]));
    let wrong = run_error(&context, "save_request", json!({"path": "shop/get", "request": {"path_variables": [{"key": "idd", "value": "1"}]}}));
    assert!(wrong.contains("idd"), "{wrong}");
}

#[test]
fn an_approved_run_covers_the_path_values() {
    let s = shop();
    let request = doc("{{base}}/:id", &[("id", "1")]);
    s.f.ws.write_request(&path("shop/daily/one"), &request).unwrap();
    s.f.approve_command_line("shop/daily", Some("dev"));
    let approved = || req_core::approvals_inbox::pending_approvals(&s.f.ws).decisions();
    let before = approved();
    s.f.ws.write_request(&path("shop/daily/one"), &doc("{{base}}/:id", &[("id", "2")])).unwrap();
    assert_eq!(approved(), before + 1, "another value waits for the user again");
}
