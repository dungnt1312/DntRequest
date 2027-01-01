//! The old `history.jsonl` moves into the log once, without secrets; a log entry rebuilds a
//! request.

mod common;

use common::{Fixture, TOKEN, contains, echo_server, run};
use req_core::caller_policy::Caller;
use req_core::request_from_log::{doc_from_log, resend_problem};
use req_core::request_history_import::import_history;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestBody};
use serde_json::json;
use std::sync::Arc;

#[test]
fn old_history_is_imported_once() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    std::fs::create_dir_all(&f.data_dir).unwrap();
    let file = f.data_dir.join("history.jsonl");
    let lines = [
        json!({"at_unix_ms": 1000, "doc": {"url": format!("http://a.test/x?k={TOKEN}")}, "source_path": "shop/x", "status": 200, "elapsed_ms": 4}),
        json!({"at_unix_ms": 2000, "doc": {"method": "POST", "url": "{{base}}/y"}, "status": 500}),
        json!({"at_unix_ms": 3000, "doc": {"url": "http://b.test"}, "error": "Denied: no"}),
    ];
    std::fs::write(&file, lines.map(|l| l.to_string()).join("\n") + "\nnot json\n").unwrap();
    let log = RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap();
    assert_eq!(import_history(&f.data_dir, Some(&f.ws), &log).unwrap(), 3);
    assert!(!file.exists());
    assert_eq!(import_history(&f.data_dir, Some(&f.ws), &log).unwrap(), 0);
    let rows = log.query(&LogFilter::default(), 10, 0).unwrap();
    let seen: Vec<_> = rows.iter().rev().map(|r| (r.outcome.as_str(), r.url.as_str(), r.collection.as_deref())).collect();
    assert_eq!(seen, [("ok", "http://a.test/x?k={{token}}", Some("shop")), ("http_error", "{{base}}/y", None), ("denied", "http://b.test", None)]);
    drop(log);
    assert!(!contains(&std::fs::read(f.dir.join("monitor.sqlite")).unwrap(), TOKEN));
}

/// At the first start both are moved at the same time, and the environments may not be in the vault yet.
#[test]
fn history_is_masked_with_secrets_that_still_stand_in_old_environment_files() {
    let f = Fixture::new();
    std::fs::create_dir_all(&f.data_dir).unwrap();
    std::fs::create_dir_all(f.ws.root().join("environments")).unwrap();
    let old = json!({"name": "old", "variables": [{"key": "token", "value": TOKEN, "secret": true}, {"key": "host", "value": "a.test"}]});
    std::fs::write(f.ws.root().join("environments/old.env.json"), old.to_string()).unwrap();
    let line = json!({"at_unix_ms": 1000, "doc": {"url": format!("http://a.test/x?k={TOKEN}")}, "source_path": "shop/x", "status": 200});
    std::fs::write(f.data_dir.join("history.jsonl"), line.to_string()).unwrap();
    let log = RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap();
    assert_eq!(import_history(&f.data_dir, Some(&f.ws), &log).unwrap(), 1);
    assert_eq!(log.query(&LogFilter::default(), 10, 0).unwrap()[0].url, "http://a.test/x?k={{token}}");
}

#[test]
fn a_logged_send_rebuilds_a_request_with_names() {
    let f = Fixture::new();
    let (base, port, _) = echo_server();
    f.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let mut chat = f.context(Caller::Chat);
    chat.log = Some(log.clone());
    let request = json!({"method": "POST", "url": "{{base}}/p?a=1", "headers": [{"key": "X-Key", "value": "{{token}}"}], "body": {"type": "raw", "content_type": "application/json", "text": "{\"t\":\"{{token}}\"}"}});
    run(&chat, "send_request", json!({"collection": "shop", "environment": "dev", "request": request}));
    log.flush();
    let row = log.query(&LogFilter::default(), 1, 0).unwrap().remove(0);
    let detail = log.detail(row.id).unwrap().unwrap();
    let doc = doc_from_log(&detail);
    assert_eq!(resend_problem(&detail), None);
    assert_eq!((doc.method.as_str(), doc.params.clone()), ("POST", vec![KeyValue::new("a", "1")]));
    assert!(doc.headers.iter().any(|h| h.value == "{{token}}") && doc.headers.iter().all(|h| !h.key.eq_ignore_ascii_case("content-type")));
    assert_eq!(doc.body, RequestBody::Raw { content_type: "application/json".into(), text: "{\"t\":\"{{token}}\"}".into() });
    assert!(!serde_json::to_string(&doc).unwrap().contains(TOKEN));
}
