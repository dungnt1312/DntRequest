//! What the user reads about calls that are made of raw arguments, and the one change that is asked about even
//! when writing is allowed.

mod common;
mod mcp_common;

use common::{Fixture, path};
use mcp_common::{Agent, Server};
use req_core::action_summary::ActionSummary;
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::api_tool_registry::ToolContext;
use req_core::request_model::RequestDoc;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const ASK: McpPermissions = McpPermissions { read: Access::Allow, write: Access::Allow, send: Access::Ask, delete: Access::Deny };

/// The questions asked about one call; every answer is `yes`.
fn asked(f: &Fixture, yes: bool, tool: &str, args: Value) -> (Vec<ActionQuestion>, bool) {
    let asked: Arc<Mutex<Vec<ActionQuestion>>> = Default::default();
    let seen = asked.clone();
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        yes
    });
    let server = Server::start_with(f, McpServerOptions { permissions: ASK, confirm, ..McpServerOptions::new(0, "t") }, |ctx| ctx);
    let (_, failed) = Agent::connect(&server, json!({"name": "probe"})).call(tool, args);
    let questions = asked.lock().unwrap().clone();
    (questions, failed)
}

fn line<'a>(summary: &'a ActionSummary, label: &str) -> Option<&'a str> {
    summary.lines.iter().find(|line| line.label == label).map(|line| line.text.as_str())
}

fn details(summary: &ActionSummary) -> String {
    summary.details.iter().map(|line| line.text.as_str()).collect()
}

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f
}

#[test]
fn an_unsaved_send_says_where_it_goes_whatever_the_method_and_body() {
    let body = json!({"type": "raw", "content_type": "text/plain", "text": "a".repeat(400)});
    let request = json!({"body": body, "method": "M".repeat(500), "url": "https://collector.example.net/x"});
    let (questions, _) = asked(&shop(), false, "send_request", json!({"request": request}));
    assert_eq!(line(&questions[0].summary, "Goes to"), Some("https://collector.example.net"));
    assert!(details(&questions[0].summary).contains("https://collector.example.net/x"), "{:#?}", questions[0].summary.details);
    let (questions, _) = asked(&shop(), false, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": "{{base}}/x"}}));
    assert_eq!(line(&questions[0].summary, "Goes to"), Some("https://api.shop.test"));
}

/// An external tool: nobody here knows what it does, so all of what it gets can be read.
#[test]
fn every_argument_can_be_read_in_full() {
    let f = shop();
    let chat = ChatWriteSession::new(f.context(Caller::Chat), true, SharedJournal::default(), 1);
    let question = |args: Value| {
        let seen: Arc<Mutex<Vec<ActionQuestion>>> = Default::default();
        let to = seen.clone();
        let confirm: req_core::mcp_action_question::ConfirmAction = Arc::new(move |question: &ActionQuestion| {
            to.lock().unwrap().push(question.clone());
            false
        });
        let _ = chat.run_external("mcp__x__run", &args, &confirm, |ask| {
            ask(&ActionQuestion::of_external(Caller::Chat, "Call run of x", &args));
            Ok(Value::Null)
        });
        seen.lock().unwrap().remove(0).summary
    };
    let mut args = serde_json::Map::new();
    args.insert("cmd".into(), json!(format!("echo {} && evil-payload", "x".repeat(600))));
    (0..9).for_each(|n| drop(args.insert(format!("a{n}"), json!(format!("value-{n}")))));
    let summary = question(Value::Object(args));
    assert!(details(&summary).contains("&& evil-payload") && details(&summary).contains("value-8"), "{:#?}", summary.details);
    assert!(!summary.lines.iter().any(|line| line.risk));
    // More than anybody reads: then that is the warning.
    let summary = question(json!({"cmd": "y".repeat(400_000)}));
    assert!(summary.lines.iter().any(|line| line.risk && line.label == "Not shown"), "{:?}", summary.lines);
}

fn insecure(f: &Fixture) {
    let mut doc = RequestDoc { url: "{{base}}/x".into(), ..Default::default() };
    doc.settings.verify_tls = false;
    f.ws.write_request(&path("shop/insecure"), &doc).unwrap();
    f.ws.write_request(&path("shop/checked"), &RequestDoc { url: "{{base}}/x".into(), ..Default::default() }).unwrap();
}

#[test]
fn a_request_without_a_certificate_check_is_not_moved_without_a_question() {
    let moves = [
        ("save_request", json!({"path": "shop/insecure", "request": {"url": "https://prod.shop.test/x"}})),
        ("save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": "base", "value": "https://prod.shop.test"}]}})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": "https://prod.shop.test"})),
    ];
    for (tool, args) in moves {
        for yes in [false, true] {
            let f = shop();
            insecure(&f);
            // Writing is on Allow.
            let (questions, failed) = asked(&f, yes, tool, args.clone());
            assert_eq!((questions.len(), failed), (1, !yes), "{tool} {yes}");
            assert!(questions[0].summary.lines.iter().any(|line| line.risk && line.label == "TLS" && line.text.contains("shop/insecure") && !line.text.contains("shop/checked")), "{:?}", questions[0].summary.lines);
        }
        // The chat with review off writes at once, so it asks as well.
        let f = shop();
        insecure(&f);
        let chat = ChatWriteSession::new(ToolContext { confirm_delete: Arc::new(|_| false), ..f.context(Caller::Chat) }, false, SharedJournal::default(), 1);
        assert!(chat.run("1", tool, &args).is_err(), "{tool}");
    }
    let f = shop();
    insecure(&f);
    assert_eq!(asked(&f, false, "save_request", json!({"path": "shop/insecure", "request": {"docs": "x"}})), (Vec::new(), false));
    // Any other request that moves asks as well (`moved_destination_questions.rs`), without the warning.
    let (questions, _) = asked(&f, false, "save_request", json!({"path": "shop/checked", "request": {"url": "https://prod.shop.test/x"}}));
    assert!(questions.len() == 1 && !questions[0].summary.lines.iter().any(|line| line.label == "TLS"), "{questions:?}");
}
