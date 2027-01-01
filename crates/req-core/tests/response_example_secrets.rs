//! An example saved from a real answer holds no secret, whatever kind it is: real gateway, local server, vault and files.
//! What an agent reads is checked as well as the file.

mod command_common;
mod common;
mod hook_common;

use common::{Fixture, TOKEN, path, run};
use req_core::caller_policy::Caller;
use req_core::capture_approvals::confirm_captures;
use req_core::http_request_sender::ResponseData;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::request_settings::RequestSettings;
use req_core::response_examples_store::{edit_example, list_example_entries, save_noted_example};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::json;
use std::sync::Arc;

const FRESH: &str = "fresh-5d41402abc4b";
const CAPTURED: &str = "captured-9b74c9897b";
const RUN_ONLY: &str = "run-only-0cc175b9c0";
const COOKIE: &str = "cookie-900150983cd2";

/// Repeats what it got and adds a token, two values to capture and a cookie of its own.
fn server() -> (String, u16) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let headers: Vec<_> = request.headers().iter().map(|h| format!("{}: {}", h.field, h.value)).collect();
            let answer = json!({"access_token": FRESH, "again": FRESH, "value": CAPTURED, "once": RUN_ONLY, "seen": headers, "url": request.url(), "body": body, "user": "ada", "session": 48213, "said": format!("sid is {COOKIE}")});
            let header = |k: &str, v: String| tiny_http::Header::from_bytes(k, v).unwrap();
            let answer = tiny_http::Response::from_string(answer.to_string());
            let _ = request.respond(answer.with_header(header("Set-Cookie", format!("sid={COOKIE}; Path=/"))).with_header(header("X-Echo", TOKEN.into())).with_header(header("X-Auth-Token", FRESH.into())));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

fn shop() -> Fixture {
    let (base, port) = server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    f
}

fn sent(f: &Fixture, doc: &RequestDoc) -> Arc<ResponseData> {
    f.ws.write_request(&path("shop/login"), doc).unwrap();
    let outcome = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path("shop/login"), doc, Some("dev"), Caller::User);
    let SendOutcome::Sent { response, .. } = outcome else { panic!("{outcome:?}") };
    Arc::new(response)
}

/// The file, and what an agent gets.
fn saved(f: &Fixture, item: &str, doc: &RequestDoc, response: &ResponseData) -> [String; 2] {
    save_noted_example(&f.ws, &path(item), "one", "seen with a real send", doc, response).unwrap();
    [f.file(&format!("{item}.examples/one.json")), run(&f.context(Caller::Mcp), "read_response_example", json!({"path": item, "label": "one"})).to_string()]
}

#[track_caller]
fn assert_none(texts: &[String], secrets: &[&str]) {
    for text in texts {
        for secret in secrets {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
    }
}

#[test]
fn environment_secrets_basic_pairs_and_fresh_tokens_are_not_saved() {
    let f = shop();
    let doc = RequestDoc {
        method: "POST".into(),
        url: "{{base}}/x?key={{token}}".into(),
        headers: vec![KeyValue::new("X-Key", "{{token}}"), KeyValue::new("X-Api-Key", "pasted-literal-11")],
        auth: AuthConfig::Basic { username: "ada".into(), password: "{{token}}".into() },
        body: RequestBody::Raw { content_type: "text/plain".into(), text: "t={{token}}".into() },
        ..Default::default()
    };
    let response = sent(&f, &doc);
    let raw = response.body_text().unwrap().to_string();
    assert!(raw.contains(TOKEN) && raw.contains("Basic YWRhOn") && raw.contains(FRESH), "{raw}");
    let texts = saved(&f, "shop/login", &doc, &response);
    assert_none(&texts, &[TOKEN, "YWRhOn", FRESH, COOKIE, "pasted-literal-11", "48213"]);
    for text in &texts {
        assert!(text.contains("{{token}}") && text.contains("ada") && text.contains("seen with a real send"), "{text}");
    }
    let file: serde_json::Value = serde_json::from_str(&texts[0]).unwrap();
    let body: serde_json::Value = serde_json::from_str(file["response"]["body"].as_str().unwrap()).expect("still JSON");
    assert_eq!((body["access_token"].clone(), body["again"].clone()), (json!("{{access_token}}"), json!("{{access_token}}")));
}

#[test]
fn captured_values_are_not_saved_confirmed_or_not() {
    for confirmed in [true, false] {
        let f = shop();
        let capture = |at: &str, into: &str, scope: CaptureScope| Capture { path: at.into(), into: into.into(), scope, ..Default::default() };
        let doc = RequestDoc { url: "{{base}}/x".into(), captures: vec![capture("$.value", "kept", CaptureScope::default()), capture("$.once", "short", CaptureScope::Run)], ..Default::default() };
        f.ws.write_request(&path("shop/login"), &doc).unwrap();
        if confirmed {
            confirm_captures(&f.ws, &path("shop/login"), &doc, &[]).unwrap();
        }
        let response = sent(&f, &doc);
        let texts = saved(&f, "shop/login", &doc, &response);
        assert_none(&texts, &[CAPTURED, RUN_ONLY]);
    }
}

#[test]
fn cookies_are_not_saved_even_when_the_jar_is_off() {
    for cookies in [true, false] {
        let f = shop();
        let doc = RequestDoc { url: "{{base}}/x".into(), settings: RequestSettings { cookies, ..Default::default() }, ..Default::default() };
        sent(&f, &doc);
        let response = sent(&f, &doc);
        assert_none(&saved(&f, "shop/login", &doc, &response), &[COOKIE]);
    }
}

#[test]
fn the_value_of_a_command_is_not_saved() {
    let shop = command_common::shop();
    let doc = command_common::request();
    shop.f.ws.write_request(&path("shop/orders"), &doc).unwrap();
    let outcome = shop.send(&doc);
    let SendOutcome::Sent { response, .. } = &outcome else { panic!("{outcome:?}") };
    assert!(response.body_text().unwrap().contains(command_common::VALUE));
    assert_none(&saved(&shop.f, "shop/orders", &doc, response), &[command_common::VALUE]);
}

#[test]
fn what_a_hook_made_of_a_secret_is_not_saved_and_its_script_neither() {
    let shop = hook_common::shop();
    let mut doc = hook_common::request("request.headers.set('X-Sign', crypto.hmacSha256(vars.get('token'), 'x'));", "");
    doc.hooks.imported.before = "imported-script-text".into();
    let outcome = shop.send_approved(&doc, Caller::User);
    let SendOutcome::Sent { response, .. } = &outcome else { panic!("{outcome:?}") };
    let echo = response.body_text().unwrap().to_string();
    let signature = echo.lines().find_map(|line| line.to_lowercase().strip_prefix("x-sign: ").map(String::from)).unwrap();
    assert_eq!(signature.len(), 64, "{echo}");
    assert_none(&saved(&shop.f, hook_common::REQUEST, &doc, response), &[&signature, "imported-script-text", "hmacSha256"]);
}

#[test]
fn names_and_notes_are_checked_and_can_be_changed() {
    let f = shop();
    let doc = RequestDoc { url: "{{base}}/x".into(), ..Default::default() };
    let response = sent(&f, &doc);
    let at = path("shop/login");
    let error = save_noted_example(&f.ws, &at, TOKEN, "", &doc, &response).unwrap_err().to_string();
    assert!(error.contains("secret") && !error.contains(TOKEN), "{error}");
    save_noted_example(&f.ws, &at, "one", &format!("used {TOKEN}"), &doc, &response).unwrap();
    save_noted_example(&f.ws, &at, "two", "", &doc, &response).unwrap();
    assert!(f.file("shop/login.examples/one.json").contains("used {{token}}"));
    edit_example(&f.ws, &at, "one", "One", "better").unwrap();
    edit_example(&f.ws, &at, "One", "created", "better").unwrap();
    assert!(edit_example(&f.ws, &at, "created", "TWO", "").unwrap_err().to_string().contains("already"));
    assert!(edit_example(&f.ws, &at, "created", TOKEN, "").is_err());
    let entries = list_example_entries(&f.ws, &at).unwrap();
    assert_eq!(entries.iter().map(|e| (e.label.as_str(), e.status, e.note.as_str())).collect::<Vec<_>>(), [("created", 200, "better"), ("two", 200, "")]);
    assert_eq!(std::fs::read_dir(f.ws.root().join("shop/login.examples")).unwrap().count(), 2);
}
