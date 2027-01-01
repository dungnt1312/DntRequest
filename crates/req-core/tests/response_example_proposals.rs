//! `save_response_example` and the examples of an imported Postman collection. Real MCP server, vault and files.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, details, files, lines, over_mcp};
use common::{Fixture, TOKEN, path, run};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::SharedJournal;
use req_core::postman_collection_import::import_postman_v21;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::response_examples_store::{list_examples, read_example};
use serde_json::{Value, json};

const TOOL: &str = "save_response_example";

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    // A literal the user has in the request.
    let doc = RequestDoc { method: "POST".into(), url: "{{base}}/login".into(), headers: vec![KeyValue::new("X-Pasted", TOKEN)], ..Default::default() };
    f.ws.write_request(&path("shop/login"), &doc).unwrap();
    f
}

fn example() -> Value {
    json!({"path": "shop/login", "label": "wrong password", "status": 401, "status_text": "Unauthorized", "headers": [{"key": "Content-Type", "value": "application/json"}], "body": "{\"error\": \"no such user\"}", "note": "for the docs"})
}

#[test]
fn an_agent_proposes_an_example_and_the_user_sees_it_whole() {
    let f = shop();
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &example());
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    let (lines, details) = (lines(&told.asked[0]), details(&told.asked[0]));
    assert!(lines.contains("New example: wrong password of shop/login: 401 Unauthorized") && lines.contains("Note: for the docs"), "{lines}");
    assert!(details.contains("no such user") && details.contains("Content-Type: application/json"), "{details}");
    let saved = read_example(&f.ws, &path("shop/login"), "wrong password").unwrap();
    assert_eq!((saved.response.status, saved.note.as_str(), saved.request.method.as_str()), (401, "for the docs", "POST"));
    assert!(!f.file("shop/login.examples/wrong password.json").contains(TOKEN), "the request in it is masked");
    let read = run(&f.context(Caller::Mcp), "read_response_example", json!({"path": "shop/login", "label": "wrong password"}));
    assert_eq!(read["note"], "for the docs");
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &example());
    assert!(bulk_common::lines(&told.asked[0]).contains("! Replaces example: wrong password"), "{:?}", told.asked);
}

#[test]
fn a_no_a_secret_and_a_bad_example_write_nothing() {
    let f = shop();
    let before = files(&f);
    assert!(over_mcp(&f, Access::Ask, || false, TOOL, &example()).text.contains("refused by the user"));
    assert!(over_mcp(&f, Access::Deny, || true, TOOL, &example()).failed);
    let with = |key: &str, value: Value| {
        let mut args = example();
        args[key] = value;
        args
    };
    for (args, why) in [
        (with("body", json!(format!("t {TOKEN}"))), "Refused"),
        (with("path", json!("shop/nothing")), "no saved request"),
        (with("label", json!("a/b")), "/"),
        (with("status", json!(42)), "status"),
        (with("body", json!("x".repeat(257 * 1024))), "at most 256 KB"),
        (with("headers", json!(vec![json!({"key": "A", "value": "b"}); 101])), "at most 100"),
        (with("note", json!("n".repeat(2001))), "at most 2000"),
        (with("headers", json!("A: b")), "headers"),
    ] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
        assert!(told.failed && told.text.contains(why), "{why}: {}", told.text);
        assert!(files(&f) == before, "{why}");
    }
}

#[test]
fn in_a_reviewed_chat_it_waits_with_the_secrets_already_hidden() {
    let f = shop();
    let before = files(&f);
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    session.run("1", "save_request", &json!({"path": "shop/new", "request": {"url": "{{base}}/new"}})).unwrap();
    for (call, item) in [("2", "shop/new"), ("3", "shop/login"), ("4", "shop/login")] {
        let mut args = example();
        args["path"] = json!(item);
        let answer = session.run(call, TOOL, &args).unwrap();
        assert!(answer["review"].as_str().unwrap().contains("staged") && !answer.to_string().contains(TOKEN), "{answer}");
    }
    assert!(files(&f) == before);
    // The example needs its request, so both are applied.
    let id = journal.lock().unwrap().find(1, "2").unwrap().id;
    assert_eq!(journal.lock().unwrap().apply(id, &f.ws).unwrap(), ["1", "2"]);
    let (_, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(!f.file("shop/login.examples/wrong password.json").contains(TOKEN));
    let report = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(report.skipped.is_empty() && files(&f) == before, "{report:?}");
}

#[test]
fn an_existing_example_can_be_replaced_in_a_reviewed_chat() {
    let f = shop();
    let journal = SharedJournal::default();
    chat(&f, false, &journal).run("1", TOOL, &example()).unwrap();
    let mut other = example();
    other["status"] = json!(403);
    chat(&f, true, &journal).run("2", TOOL, &other).unwrap();
    let (_, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read_example(&f.ws, &path("shop/login"), "wrong password").unwrap().response.status, 403);
}

fn postman() -> Value {
    let response = |name: &str, code: u16, body: &str| json!({"name": name, "code": code, "status": "Text", "header": [{"key": "Content-Type", "value": "application/json"}, {"key": "Set-Cookie", "value": "sid=imported-cookie-1; Path=/"}], "body": body, "originalRequest": {"method": "POST", "url": "https://a.test/login?v=1", "header": [{"key": "Authorization", "value": "Bearer original-literal-1"}]}});
    json!({
        "info": {"name": "Pets", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "variable": [{"key": "secret_word", "value": "collection-secret-1", "type": "secret"}],
        "item": [
            {"name": "login", "request": {"method": "POST", "url": "https://a.test/login"}, "event": [{"listen": "test", "script": {"exec": ["imported-script-text"]}}],
             "response": [response("ok", 200, "{\"token\":\"imported-token-1\",\"echo\":\"collection-secret-1\",\"user\":\"ada\"}"), response("ok", 201, "{}"), response("a/b", 400, "no"), {"name": "bare", "code": 204, "header": null, "body": null}]},
            {"name": "login.examples", "item": [{"name": "x", "request": "https://a.test"}]},
            {"name": "plain", "request": "https://a.test/plain", "response": []}
        ]
    })
}

const IMPORTED: [&str; 5] = ["imported-token-1", "collection-secret-1", "imported-cookie-1", "original-literal-1", "imported-script-text"];

#[test]
fn postman_responses_become_examples_without_their_credentials() {
    let f = shop();
    let mut json = postman();
    let summary = import_postman_v21(&json, &f.ws).unwrap();
    assert!(summary.skipped.iter().any(|note| note.contains("Pets/login") && note.contains("example")), "a folder is in the way: {:?}", summary.skipped);
    json["item"][1]["name"] = json!("other");
    let collection = import_postman_v21(&json, &f.ws).unwrap().collection;
    let at = path(&format!("{collection}/login"));
    assert_eq!(list_examples(&f.ws, &at).unwrap(), ["a-b", "bare", "ok", "ok (2)"]);
    let ok = read_example(&f.ws, &at, "ok").unwrap();
    assert_eq!((ok.response.status, ok.response.status_text.as_str(), ok.request.method.as_str(), ok.request.params.len()), (200, "Text", "POST", 1));
    assert!(ok.response.body.as_ref().unwrap().contains("\"user\":\"ada\"") && ok.response.body.as_ref().unwrap().contains("{{secret_word}}"), "{ok:?}");
    for (name, content) in files(&f).iter().filter(|(name, _)| name.contains(".examples/")) {
        let text = String::from_utf8_lossy(content);
        assert!(!IMPORTED.iter().any(|secret| text.contains(secret)), "{name}: {text}");
    }
}

#[test]
fn an_agent_imports_them_too_and_the_question_says_so() {
    let f = shop();
    let told = over_mcp(&f, Access::Ask, || true, "import_collection", &json!({"text": postman().to_string().replace("login.examples", "other")}));
    assert!(!told.failed, "{}", told.text);
    let shown = format!("{}{}", lines(&told.asked[0]), details(&told.asked[0]));
    assert!(shown.contains("Examples: 4") && shown.contains("Pets/login: ok, 200"), "{shown}");
    assert_eq!(list_examples(&f.ws, &path("Pets/login")).unwrap().len(), 4);
    let read = run(&f.context(Caller::Mcp), "read_response_example", json!({"path": "Pets/login", "label": "ok"})).to_string();
    assert!(!IMPORTED.iter().any(|secret| read.contains(secret) || shown.contains(secret) || told.text.contains(secret)), "{read} {shown}");
}
