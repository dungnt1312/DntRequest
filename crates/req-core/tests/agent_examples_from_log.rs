//! Examples made from a logged answer, renamed, and listed with what they show; also in the review mode of the chat.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, lines, over_mcp};
use common::{Fixture, TOKEN, echo_server, path, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::SharedJournal;
use req_core::project_ref::ProjectKey;
use req_core::request_log_record::LogRecord;
use req_core::request_log_store::RequestLog;
use req_core::response_examples_store::{list_examples, read_example};
use serde_json::{Value, json};
use std::sync::Arc;

struct Shop {
    f: Fixture,
    log: Arc<RequestLog>,
}

impl Shop {
    /// `shop/echo` was sent once with the secret `token`.
    fn new() -> (Self, i64) {
        let f = Fixture::new();
        let (base, port, _) = echo_server();
        f.shop_dev(&base, port);
        let log = Arc::new(RequestLog::open(&f.dir.join("requests.sqlite")).unwrap());
        let shop = Self { f, log };
        let ctx = shop.ctx();
        run(&ctx, "save_request", json!({"path": "shop/echo", "request": {"url": "{{base}}/echo", "headers": [{"key": "X-Token", "value": "{{token}}"}]}}));
        run(&ctx, "send_request", json!({"path": "shop/echo", "environment": "dev"}));
        let id = run(&ctx, "query_request_log", json!({}))["rows"][0]["id"].as_i64().unwrap();
        (shop, id)
    }

    fn ctx(&self) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), ..self.f.context(Caller::Mcp) }
    }

    fn row(&self, edit: impl FnOnce(&mut LogRecord)) -> i64 {
        let mut record = LogRecord { at_ms: req_core::app_paths::now_ms() + 60_000, project: Some(ProjectKey::of(&self.f.ws)), caller: "user".into(), method: "GET".into(), url: "http://a.test".into(), outcome: "ok".into(), status: Some(200), response_body: Some("{}".into()), ..Default::default() };
        edit(&mut record);
        self.log.append(record);
        self.log.flush();
        let all = self.log.query(&Default::default(), 1, 0).unwrap();
        all[0].id
    }
}

fn from_log(label: &str, id: i64) -> Value {
    json!({"path": "shop/echo", "label": label, "from_log": id, "note": "seen today"})
}

#[test]
fn an_example_takes_the_answer_of_a_logged_send_with_secrets_hidden() {
    let (shop, id) = Shop::new();
    run(&shop.ctx(), "save_response_example", from_log("real", id));
    let example = read_example(&shop.f.ws, &path("shop/echo"), "real").unwrap();
    let body = example.response.body.unwrap();
    assert_eq!((example.response.status, example.note.as_str()), (200, "seen today"));
    assert!(body.contains("/echo") && body.contains("{{token}}") && !body.contains(TOKEN), "{body}");
    let file = shop.f.file("shop/echo.examples/real.json");
    assert!(!file.contains(TOKEN), "{file}");
}

#[test]
fn only_a_send_of_this_project_that_no_hook_made_counts() {
    let (shop, id) = Shop::new();
    let other = shop.row(|record| record.project = Some(ProjectKey::of_dir(&shop.f.dir)));
    let unassigned = shop.row(|record| record.project = None);
    let by_hook = shop.row(|record| (record.parent_send_id, record.sent_by_hook) = (Some("p".into()), Some("request before".into())));
    let texts: Vec<String> = [other, unassigned, by_hook, 999_999].into_iter().map(|id| run_error(&shop.ctx(), "save_response_example", from_log("x", id))).collect();
    assert!(texts.iter().all(|text| *text == texts[0]) && texts[0].contains("log"), "one answer for all, which tells nothing about the row: {texts:?}");
    assert!(!texts[0].contains("999"));
    let blocked = shop.row(|record| (record.status, record.response_body) = (None, None));
    assert!(run_error(&shop.ctx(), "save_response_example", from_log("x", blocked)).contains("no answer"));

    let mut both = from_log("x", id);
    both["status"] = json!(200);
    assert!(run_error(&shop.ctx(), "save_response_example", both).contains("from_log"));
    assert!(run_error(&shop.ctx(), "save_response_example", json!({"path": "shop/echo", "label": "x"})).contains("status"));
    assert!(list_examples(&shop.f.ws, &path("shop/echo")).unwrap().is_empty());
}

#[test]
fn examples_are_listed_with_status_and_note() {
    let (shop, _) = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_response_example", json!({"path": "shop/echo", "label": "gone", "status": 404, "status_text": "Not Found", "note": "made up"}));
    std::fs::write(shop.f.ws.root().join("shop/echo.examples/bad.json"), "{").unwrap();
    let listed = run(&ctx, "list_response_examples", json!({"path": "shop/echo"}));
    assert_eq!(listed["examples"], json!([{"label": "bad", "damaged": true}, {"label": "gone", "status": 404, "status_text": "Not Found", "note": "made up"}]));
}

#[test]
fn an_example_is_renamed_with_its_content() {
    let (shop, id) = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_response_example", from_log("real", id));
    let before = read_example(&shop.f.ws, &path("shop/echo"), "real").unwrap();
    let rename = json!({"path": "shop/echo", "label": "found", "rename_from": "real"});
    let told = over_mcp(&shop.f, Access::Ask, || true, "save_response_example", &rename);
    assert!(!told.failed, "{}", told.text);
    assert_eq!(lines(&told.asked[0]), "Renames example: real of shop/echo → found\n");
    let after = read_example(&shop.f.ws, &path("shop/echo"), "found").unwrap();
    assert_eq!((after.response, after.note, after.saved_at_ms), (before.response, before.note, before.saved_at_ms));
    assert_eq!(list_examples(&shop.f.ws, &path("shop/echo")).unwrap(), ["found"]);

    run(&ctx, "save_response_example", json!({"path": "shop/echo", "label": "seen", "rename_from": "found", "note": "another note"}));
    assert_eq!(read_example(&shop.f.ws, &path("shop/echo"), "seen").unwrap().note, "another note");
}

#[test]
fn a_rename_overwrites_nothing_and_changes_no_content() {
    let (shop, id) = Shop::new();
    let ctx = shop.ctx();
    for label in ["one", "two"] {
        run(&ctx, "save_response_example", from_log(label, id));
    }
    let rename = |label: &str, from: &str| json!({"path": "shop/echo", "label": label, "rename_from": from});
    assert!(run_error(&ctx, "save_response_example", rename("two", "one")).contains("already"));
    assert!(run_error(&ctx, "save_response_example", rename("three", "lost")).contains("lost"));
    let mut with_body = rename("three", "one");
    with_body["body"] = json!("x");
    assert!(run_error(&ctx, "save_response_example", with_body).contains("rename_from"));
    assert_eq!(list_examples(&shop.f.ws, &path("shop/echo")).unwrap(), ["one", "two"]);
}

#[test]
fn both_can_be_staged_and_taken_back() {
    let (shop, id) = Shop::new();
    let ws = &shop.f.ws;
    run(&shop.ctx(), "save_response_example", from_log("real", id));
    let journal = SharedJournal::default();
    let ctx = ToolContext { caller: Caller::Chat, ..shop.ctx() };
    let session = req_core::chat_write_session::ChatWriteSession::new(ctx, true, journal.clone(), 1);
    session.run("1", "save_response_example", &json!({"path": "shop/echo", "label": "found", "rename_from": "real"})).unwrap();
    session.run("2", "save_response_example", &from_log("second", id)).unwrap();
    assert_eq!(list_examples(ws, &path("shop/echo")).unwrap(), ["real"], "only proposed");
    let (applied, errors) = journal.lock().unwrap().apply_all(ws);
    assert!(errors.is_empty() && applied.len() == 2, "{errors:?}");
    assert_eq!(list_examples(ws, &path("shop/echo")).unwrap(), ["found", "second"]);
    let report = journal.lock().unwrap().undo_turn(1, ws);
    assert!(report.skipped.is_empty(), "{report:?}");
    assert_eq!(list_examples(ws, &path("shop/echo")).unwrap(), ["real"]);
    let _ = chat(&shop.f, false, &journal);
}
