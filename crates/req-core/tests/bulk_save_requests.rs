//! `save_requests`: a whole API in one call and one question, done as a whole or not at all, with every check of
//! `save_request`. Real MCP server, vault and files.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, details, files, lines, over_mcp};
use common::{Fixture, TOKEN, path};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::SharedJournal;
use req_core::request_model::RequestDoc;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::{Value, json};
use std::sync::Arc;

const TOOL: &str = "save_requests";

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f.ws.write_request(&path("shop/login"), &RequestDoc { method: "POST".into(), url: "{{base}}/login".into(), docs: "mine".into(), ..Default::default() }).unwrap();
    f
}

fn folder_of(n: usize) -> &'static str {
    if n.is_multiple_of(2) { "users" } else { "orders" }
}

/// 30 new requests in two folders, an existing one that changes, and an empty folder.
fn api() -> Value {
    let request = |n: usize| json!({"method": "put", "url": format!("{{{{base}}}}/items/{n}"), "auth": {"type": "bearer", "token": "{{token}}"}});
    let mut requests: Vec<Value> = (0..30).map(|n| json!({"path": format!("shop/{}/r{n:02}", folder_of(n)), "request": request(n)})).collect();
    requests.push(json!({"path": "shop/login", "request": {"url": "{{base}}/v2/login"}}));
    json!({"requests": requests, "folders": ["shop/later"]})
}

#[test]
fn one_question_shows_the_whole_batch_and_a_yes_writes_all_of_it() {
    let f = shop();
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &api());
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    assert!(told.asked[0].lists_items, "shown without pressing a button");
    let (lines, details) = (lines(&told.asked[0]), details(&told.asked[0]));
    assert!(lines.contains("Writes: 31 requests: 30 new, 1 changed"), "{lines}");
    assert!(lines.contains("! Overwrites: 1 existing request: shop/login") && lines.contains("New folder: shop/later"), "{lines}");
    assert!(lines.contains("Goes to: {{base}}"), "{lines}");
    for n in 0..30 {
        assert!(details.contains(&format!("PUT shop/{}/r{n:02}  {{{{base}}}}/items/{n}\n", folder_of(n))), "r{n}: {details}");
    }
    assert!(details.contains("POST shop/login  {{base}}/v2/login") && details.contains("{{base}}/login → {{base}}/v2/login"), "{details}");
    let answer: Value = serde_json::from_str(&told.text).unwrap();
    assert_eq!((&answer["saved"], &answer["created"], &answer["changed"]), (&json!(true), &json!(30), &json!(1)));
    assert_eq!(answer["requests"].as_array().unwrap().len(), 31);
    assert!(!told.text.contains(TOKEN));
    let new = f.ws.read_request(&path("shop/users/r02")).unwrap();
    assert_eq!((new.method.as_str(), new.url.as_str()), ("PUT", "{{base}}/items/2"));
    let changed = f.ws.read_request(&path("shop/login")).unwrap();
    assert_eq!((changed.url.as_str(), changed.docs.as_str()), ("{{base}}/v2/login", "mine"), "only the given fields change");
    assert!(f.ws.root().join("shop/later").is_dir());
}

#[test]
fn a_no_and_a_denied_group_write_nothing() {
    let f = shop();
    let before = files(&f);
    let told = over_mcp(&f, Access::Ask, || false, TOOL, &api());
    assert!(told.failed && told.asked.len() == 1 && told.text.contains("refused by the user"), "{}", told.text);
    let told = over_mcp(&f, Access::Deny, || true, TOOL, &api());
    assert!(told.failed && told.asked.is_empty(), "{}", told.text);
    assert!(files(&f) == before);
}

#[test]
fn one_bad_item_means_that_nothing_is_written() {
    let f = shop();
    f.ws.write_websocket(&path("shop/feed"), &Default::default()).unwrap();
    let before = files(&f);
    let good = json!({"path": "shop/a", "request": {"url": "https://a.test"}});
    for (bad, why) in [
        (json!({"path": "shop/feed", "request": {}}), "WebSocket"),
        (json!({"path": "../x", "request": {}}), ".."),
        (json!({"path": "shop/environments/x", "request": {}}), "environment"),
        (json!({"path": "shop/b", "request": {"nope": 1}}), "nope"),
        (json!({"path": "shop/b", "request": {"settings": {"verify_tls": false}}}), "certificate"),
        (json!({"path": "shop/b", "request": {"skipInherited": ["shop.before"]}}), "only the user"),
        (json!({"path": "shop/b"}), "request"),
        (json!({"path": "SHOP/A", "request": {}}), "twice"),
    ] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &json!({"requests": [good, bad]}));
        assert!(told.failed && told.text.contains(why) && told.text.contains("requests[1]"), "{bad}: {}", told.text);
        assert!(files(&f) == before, "{bad}");
    }
    assert!(over_mcp(&f, Access::Allow, || true, TOOL, &json!({"requests": []})).text.contains("nothing to save"));
}

#[test]
fn the_limits_name_themselves() {
    let f = shop();
    let before = files(&f);
    let many: Vec<_> = (0..501).map(|n| json!({"path": format!("shop/n{n}"), "request": {}})).collect();
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &json!({"requests": many}));
    assert!(told.failed && told.text.contains("501") && told.text.contains("at most 500"), "{}", told.text);
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &json!({"requests": [{"path": "shop/big", "request": {"docs": "x".repeat(520 * 1024)}}]}));
    assert!(told.failed && told.text.contains("at most 512 KB"), "{}", told.text);
    assert!(files(&f) == before);
}

/// A secret at any depth is a guess like in `save_request`.
#[test]
fn a_secret_in_one_of_the_items_refuses_the_call() {
    let f = shop();
    let before = files(&f);
    let args = json!({"requests": [{"path": "shop/a", "request": {}}, {"path": "shop/b", "request": {"headers": [{"key": "X", "value": format!("Bearer {TOKEN}")}]}}]});
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
    assert!(told.failed && told.text.contains("Refused") && !told.text.contains(TOKEN), "{}", told.text);
    assert!(files(&f) == before);
}

#[test]
fn scripts_in_a_batch_wait_for_the_user() {
    let f = shop();
    let args = json!({"requests": [{"path": "shop/a", "request": {"url": "https://a.test"}}, {"path": "shop/b", "request": {"url": "https://b.test", "hooks": {"before": "console.log('hello')"}}}]});
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &args);
    assert!(lines(&told.asked[0]).contains("! Hook before request: shop/b: new script") && details(&told.asked[0]).contains("console.log('hello')"), "{:#?}", told.asked);
    let answer: Value = serde_json::from_str(&told.text).unwrap();
    assert!(answer["requests"][0].get("hooks_note").is_none() && answer["requests"][1]["hooks_note"].as_str().unwrap().contains("waiting for the user"), "{answer}");
    let doc = f.ws.read_request(&path("shop/b")).unwrap();
    let outcome = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path("shop/b"), &doc, Some("dev"), Caller::Mcp);
    assert!(!matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
}

#[test]
fn a_yes_does_not_count_when_one_of_them_changed_meanwhile() {
    let f = shop();
    let ws = f.ws.clone();
    let change = move || {
        ws.write_request(&path("shop/login"), &RequestDoc { url: "https://later.test".into(), ..Default::default() }).unwrap();
        true
    };
    let told = over_mcp(&f, Access::Ask, change, TOOL, &api());
    assert!(told.failed && told.text.contains("changed since you were asked"), "{}", told.text);
    assert!(!f.ws.exists(&path("shop/users")) && !f.ws.exists(&path("shop/later")));
}

#[test]
fn a_reviewed_batch_is_applied_as_a_whole_or_not_at_all_and_can_be_undone() {
    let f = shop();
    let before = files(&f);
    let journal = SharedJournal::default();
    let answer = chat(&f, true, &journal).run("1", TOOL, &api()).unwrap();
    assert!(answer["review"].as_str().unwrap().contains("staged") && files(&f) == before, "{answer}");
    assert!(lines(&journal.lock().unwrap().find(1, "1").unwrap().summary).contains("31 requests"));
    // One of them is another file now.
    let login = f.ws.root().join("shop/login.req.json");
    let mine = std::fs::read(&login).unwrap();
    std::fs::write(&login, "{}").unwrap();
    let (applied, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(applied.is_empty() && errors[0].contains("shop/login"), "{errors:?}");
    assert!(!f.ws.exists(&path("shop/users/r00")), "nothing of it was written");
    std::fs::write(&login, mine).unwrap();
    let (applied, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(applied == ["1"] && errors.is_empty(), "{errors:?}");
    assert!(f.ws.exists(&path("shop/orders/r29")));
    let report = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(report.skipped.is_empty() && files(&f) == before, "{report:?}");
}

#[test]
fn the_chat_without_review_writes_at_once() {
    let f = shop();
    let journal = SharedJournal::default();
    chat(&f, false, &journal).run("1", TOOL, &api()).unwrap();
    assert!(f.ws.exists(&path("shop/orders/r29")) && journal.lock().unwrap().can_undo(1));
}
