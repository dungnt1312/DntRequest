//! `save_request.copy_from`: a copy of a request without what only the user may switch, and without a yes to its hooks.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::chat;
use common::{Fixture, TOKEN, path, run, run_error};
use req_core::caller_policy::Caller;
use req_core::chat_write_session::SharedJournal;
use req_core::request_hooks::{Hooks, ImportedScripts};
use req_core::request_model::{KeyValue, MultipartPart, RequestBody, RequestDoc};
use req_core::request_settings::{ProxySetting, RequestSettings};
use serde_json::{Value, json};

const IMPORTED: &str = "pm.environment.set('x', 1)";

/// A request with everything only the user can put there.
fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 1);
    let doc = RequestDoc {
        method: "POST".into(),
        url: "{{base}}/users".into(),
        headers: vec![KeyValue { description: "for support".into(), ..KeyValue::new("X-Trace", "1") }],
        body: RequestBody::Multipart { parts: vec![MultipartPart::file("scan", "C:/Users/somebody/scan.pdf"), MultipartPart::file("logo", "shop/logo.png"), MultipartPart::text("a", "1")] },
        docs: "creates a user".into(),
        settings: RequestSettings { verify_tls: false, proxy: ProxySetting::Url { url: "http://proxy.test:8080".into() }, timeout_seconds: Some(7), ..Default::default() },
        hooks: Hooks { before: "console.log(1)".into(), after: String::new(), imported: ImportedScripts { before: IMPORTED.into(), after: String::new() } },
        skip_inherited: vec!["collection.before".into()],
        ..RequestDoc::new_inheriting()
    };
    f.ws.write_request(&path("shop/create"), &doc).unwrap();
    f
}

fn copy(to: &str, request: Value) -> Value {
    let mut args = json!({"path": to, "copy_from": "shop/create"});
    if !request.is_null() {
        args["request"] = request;
    }
    args
}

#[test]
fn a_copy_has_all_but_what_is_the_users_to_switch() {
    let f = shop();
    let saved = run(&f.context(Caller::Mcp), "save_request", copy("shop/new/copy", Value::Null));
    assert_eq!((&saved["created"], &saved["copied_from"]), (&json!(true), &json!("shop/create")));
    let left_out = saved["not_copied"].to_string();
    assert!(["certificate", "proxy", "file", "imported", "skip"].iter().all(|word| left_out.contains(word)), "{left_out}");
    assert!(!saved.to_string().contains("somebody") && !saved.to_string().contains("proxy.test"), "{saved}");

    let (source, copy) = (f.ws.read_request(&path("shop/create")).unwrap(), f.ws.read_request(&path("shop/new/copy")).unwrap());
    assert_eq!((&copy.method, &copy.url, &copy.headers, &copy.docs), (&source.method, &source.url, &source.headers, &source.docs));
    assert_eq!(copy.settings, RequestSettings { timeout_seconds: Some(7), ..Default::default() });
    assert_eq!(copy.body.file_paths(), ["", "shop/logo.png"]);
    assert_eq!((copy.hooks.before.as_str(), copy.hooks.imported.is_empty(), copy.skip_inherited.is_empty()), ("console.log(1)", true, true));
    assert_eq!(source.settings.proxy, ProxySetting::Url { url: "http://proxy.test:8080".into() }, "the source stays as it is");
}

#[test]
fn the_given_fields_change_the_copy() {
    let f = shop();
    let saved = run(&f.context(Caller::Mcp), "save_request", copy("shop/copy", json!({"method": "PUT", "headers": [{"key": "X-Trace", "value": "2"}], "hooks": {"before": ""}})));
    assert_eq!((&saved["request"]["method"], &saved["request"]["url"]), (&json!("PUT"), &json!("{{base}}/users")));
    assert_eq!(saved["request"]["headers"][0]["description"], "for support");
    assert!(f.ws.read_request(&path("shop/copy")).unwrap().hooks.is_empty() && saved.get("hooks_note").is_none());
}

#[test]
fn a_copied_hook_waits_like_any_other() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    let saved = run(&ctx, "save_request", copy("shop/copy", Value::Null));
    assert!(saved["hooks_note"].as_str().unwrap().contains("waiting"), "{saved}");
    assert_eq!(run(&ctx, "read_request", json!({"path": "shop/copy"}))["hooks"][0]["state"], "waiting");
}

#[test]
fn nothing_is_overwritten_and_the_source_must_be_there() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    run(&ctx, "save_request", json!({"path": "shop/taken", "request": {"url": "http://b.test"}}));
    assert!(run_error(&ctx, "save_request", copy("shop/taken", Value::Null)).contains("already"));
    assert!(run_error(&ctx, "save_request", json!({"path": "shop/x", "copy_from": "shop/lost"})).contains("shop/lost"));
    assert!(run_error(&ctx, "save_request", json!({"path": "shop/x", "copy_from": "shop/environments/dev"})).contains("environment"));
    assert!(run_error(&ctx, "save_request", json!({"path": "shop/x"})).contains("request"), "without a source it is needed as before");
}

/// A pasted secret shows as its name when an agent reads the request; a copy, too, holds no more than that.
#[test]
fn a_pasted_secret_is_not_copied_into_another_file() {
    let f = shop();
    let mut doc = f.ws.read_request(&path("shop/create")).unwrap();
    doc.headers.push(KeyValue::new("Authorization", format!("Bearer {TOKEN}")));
    f.ws.write_request(&path("shop/create"), &doc).unwrap();
    std::fs::create_dir_all(f.ws.root().join("other")).unwrap();
    run(&f.context(Caller::Mcp), "save_request", copy("other/copy", Value::Null));
    let file = f.file("other/copy.req.json");
    assert!(file.contains("Bearer {{token}}") && !file.contains(TOKEN), "{file}");

    // Nor by way of the review copy, which has no secrets of its own to know it by.
    let journal = SharedJournal::default();
    chat(&f, true, &journal).run("1", "save_request", &copy("other/staged", Value::Null)).unwrap();
    let id = journal.lock().unwrap().find(1, "1").unwrap().id;
    journal.lock().unwrap().apply(id, &f.ws).unwrap();
    let file = f.file("other/staged.req.json");
    assert!(file.contains("Bearer {{token}}") && !file.contains(TOKEN) && !file.contains("somebody"), "{file}");
}

#[test]
fn many_copies_can_be_made_in_one_call() {
    let f = shop();
    run(&f.context(Caller::Mcp), "save_requests", json!({"requests": [copy("shop/one", Value::Null), copy("shop/two", json!({"method": "PUT"}))]}));
    assert_eq!((f.ws.read_request(&path("shop/one")).unwrap().method, f.ws.read_request(&path("shop/two")).unwrap().method), ("POST".to_string(), "PUT".to_string()));
}
