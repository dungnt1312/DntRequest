//! Every gateway outcome becomes one masked log row, and the log tools read them.

mod common;

use common::{Fixture, TOKEN, contains, echo_server, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Caller, CallerPolicy};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::send_gateway::{SendContext, send};
use req_core::request_model::RequestDoc;
use req_core::trusted_collection_store::CaptureMode;
use serde_json::{Value, json};
use std::sync::Arc;

fn logged(f: &Fixture, caller: Caller, log: &Arc<RequestLog>) -> ToolContext {
    ToolContext { log: Some(log.clone()), ..f.context(caller) }
}

fn inline(url: &str, environment: &str) -> Value {
    let request = json!({"url": url, "headers": [{"key": "X-Key", "value": "{{token}}"}]});
    json!({"collection": "shop", "environment": environment, "request": request})
}

#[test]
fn every_outcome_is_logged_once_without_secrets() {
    let f = Fixture::new();
    let (base, port, _) = echo_server();
    f.shop_dev(&base, port);
    let file = f.dir.join("monitor.sqlite");
    let log = Arc::new(RequestLog::open(&file).unwrap());
    let chat = logged(&f, Caller::Chat, &log);
    let mcp = logged(&f, Caller::Mcp, &log);

    run(&chat, "send_request", inline("{{base}}/fine/{{token}}", "dev"));
    run(&chat, "send_request", inline("{{base}}/missing", "dev"));
    run_error(&chat, "send_request", inline("http://127.0.0.1:1/x", "dev"));
    f.trusted("shop").set_allowed_hosts(vec!["127.0.0.1:1".into()]).unwrap();
    run_error(&chat, "send_request", inline("http://127.0.0.1:1/refused", "dev"));
    run_error(&chat, "send_request", inline("{{base}}/blocked", "dev"));
    f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    run_error(&mcp, "send_request", inline("{{base}}/denied", "dev"));
    log.flush();

    let mut rows = log.query(&LogFilter::default(), 100, 0).unwrap();
    rows.reverse();
    let outcomes: Vec<(&str, &str)> = rows.iter().map(|r| (r.caller.as_str(), r.outcome.as_str())).collect();
    assert_eq!(
        outcomes,
        [("chat", "ok"), ("chat", "http_error"), ("chat", "blocked"), ("chat", "network_error"), ("chat", "blocked"), ("mcp", "denied")]
    );
    assert!(rows.iter().all(|r| r.collection.as_deref() == Some("shop") && r.environment.as_deref() == Some("dev")));

    let all = run(&chat, "query_request_log", json!({"include_bodies": true}));
    assert_eq!(all["rows"].as_array().unwrap().len(), 6);
    assert!(all.to_string().contains("x-key: {{token}}") && !all.to_string().contains(TOKEN), "{all}");
    let some = run(&mcp, "query_request_log", json!({"callers": ["chat"], "outcomes": ["http_error"], "limit": 500}));
    assert_eq!(some["rows"][0]["status"], 404);
    assert_eq!(some["rows"].as_array().unwrap().len(), 1);
    assert!(some["rows"][0].get("response_body").is_none());
    run_error(&chat, "query_request_log", json!({"callers": "chat"}));

    let stats = run(&chat, "request_stats", json!({"collection": "shop", "from_ms": 0}));
    assert_eq!((&stats["kpis"]["requests"], &stats["kpis"]["errors"], &stats["kpis"]["blocked"]), (&json!(6), &json!(2), &json!(2)));
    assert_eq!(stats["kpis"]["denied"], 1);
    assert_eq!(stats["top_failing"].as_array().unwrap().len(), 2);

    drop((chat, mcp));
    drop(log);
    for name in ["monitor.sqlite", "monitor.sqlite-wal"] {
        if let Ok(bytes) = std::fs::read(f.dir.join(name)) {
            assert!(!contains(&bytes, TOKEN), "{name}");
        }
    }
    assert!(contains(&std::fs::read(&file).unwrap(), "{{token}}"));
}

#[test]
fn capture_mode_and_caller_detail() {
    let f = Fixture::new();
    let (base, port, _) = echo_server();
    f.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    ctx.log = Some(log.clone());
    ctx.caller_detail = Some("claude-code".into());
    let fire = |path: &str| {
        let doc = RequestDoc { url: format!("{{{{base}}}}/{path}"), ..Default::default() };
        send(&ctx, &doc, Some("shop"), Some("dev"), Caller::User);
        log.flush();
        let row = log.query(&LogFilter::default(), 1, 0).unwrap().remove(0);
        assert_eq!(row.caller_detail.as_deref(), Some("claude-code"));
        log.detail(row.id).unwrap().unwrap().response_body.is_some()
    };
    assert!(fire("a"));
    f.trusted("shop").set_capture_mode(CaptureMode::Errors).unwrap();
    assert!(!fire("b") && fire("missing"));
    f.trusted("shop").set_capture_mode(CaptureMode::Off).unwrap();
    assert!(!fire("missing"));
}

#[test]
fn log_tools_say_when_there_is_no_log() {
    let f = Fixture::new();
    for tool in ["query_request_log", "request_stats"] {
        assert!(run_error(&f.context(Caller::Chat), tool, json!({})).contains("request log is not enabled"));
    }
}
