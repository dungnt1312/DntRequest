//! `import_collection`: text of another program becomes a new collection, with the readers and the vault handling of the
//! app's own import, behind the same question and gate as every other write. Real MCP server, vault and files.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, details, files, lines, over_mcp};
use common::{Fixture, TOKEN, path, run};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::SharedJournal;
use req_core::collection_environment_store::CollectionEnvironments;
use serde_json::{Value, json};

const TOOL: &str = "import_collection";
const LITERAL: &str = "literal-credential-71a9";
const SCRIPT: &str = "pm.environment.set('from_script', 1)";

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f
}

/// Named like the collection that is there already.
fn postman() -> Value {
    let request = |name: &str, method: &str, url: &str| json!({"name": name, "request": {"method": method, "url": url}});
    let mut login = request("login", "POST", "{{host}}/login");
    login["request"]["header"] = json!([{"key": "X-Api-Key", "value": LITERAL}]);
    login["event"] = json!([{"listen": "prerequest", "script": {"exec": [SCRIPT]}}]);
    json!({
        "info": {"name": "shop", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "variable": [{"key": "host", "value": "https://pets.test"}],
        "item": [{"name": "users", "item": [login, request("list", "GET", "{{host}}/users")]}, request("ping", "GET", "https://ping.test/")]
    })
}

fn text(value: &Value) -> Value {
    json!({"text": value.to_string()})
}

#[test]
fn a_postman_collection_is_shown_whole_and_becomes_a_new_collection() {
    let f = shop();
    let shop_before: Vec<_> = files(&f).into_iter().collect();
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &text(&postman()));
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    let (lines, details) = (lines(&told.asked[0]), details(&told.asked[0]));
    assert!(lines.contains("New collection: shop (2), from Postman: 3 requests") && lines.contains("Overwrites: nothing"), "{lines}");
    assert!(lines.contains("https://ping.test") && lines.contains("New secrets: x_api_key"), "{lines}");
    assert!(lines.contains("Scripts: 1, kept as notes"), "{lines}");
    for row in ["POST shop (2)/users/login  {{host}}/login", "GET shop (2)/users/list  {{host}}/users", "GET shop (2)/ping  https://ping.test/"] {
        assert!(details.contains(row), "{row}: {details}");
    }
    let everything = format!("{lines}{details}{}", told.text);
    assert!(!everything.contains(LITERAL) && !everything.contains("from_script"), "{everything}");

    let answer: Value = serde_json::from_str(&told.text).unwrap();
    assert_eq!((&answer["collection"], &answer["format"], answer["requests"].as_array().unwrap().len()), (&json!("shop (2)"), &json!("Postman"), 3));
    assert_eq!(answer["secrets_stored"], json!(["x_api_key"]));
    let now = files(&f);
    assert!(shop_before.iter().all(|(name, content)| now[name] == *content), "nothing that was there is touched");
    assert!(!now.values().any(|content| String::from_utf8_lossy(content).contains(LITERAL)), "the literal is in the vault only");
    let environments = CollectionEnvironments::open(&f.ws, "shop (2)").unwrap();
    let environment = environments.load(&environments.list().unwrap()[0]).unwrap();
    assert!(environment.variables.iter().any(|v| v.key == "x_api_key" && v.value == LITERAL && v.secret));
    // The note is there for the user, its text is not for an agent.
    assert!(f.ws.read_request(&path("shop (2)/users/login")).unwrap().hooks.imported.before.contains("from_script"));
    assert!(!run(&f.context(Caller::Mcp), "read_request", json!({"path": "shop (2)/users/login"})).to_string().contains("from_script"));
}

#[test]
fn a_no_and_a_denied_group_import_nothing() {
    let f = shop();
    let before = files(&f);
    assert!(over_mcp(&f, Access::Ask, || false, TOOL, &text(&postman())).text.contains("refused by the user"));
    let told = over_mcp(&f, Access::Deny, || true, TOOL, &text(&postman()));
    assert!(told.failed && told.asked.is_empty() && files(&f) == before, "{}", told.text);
}

#[test]
fn curl_commands_http_files_and_openapi_are_read_too() {
    let f = shop();
    let curl = format!("curl -k https://a.test/users \\\n  -H 'Authorization: Bearer {LITERAL}'\n\ncurl -X POST https://a.test/users -d '\ncurl is only text here'\n");
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &json!({"text": curl, "name": "from docs"}));
    assert!(!told.failed && !told.text.contains(LITERAL) && told.text.contains("ignored: -k"), "{}", told.text);
    let answer: Value = serde_json::from_str(&told.text).unwrap();
    assert_eq!((&answer["collection"], answer["requests"].as_array().unwrap().len()), (&json!("from docs"), 2), "{answer}");
    let first = f.ws.read_request(&path(answer["requests"][0]["path"].as_str().unwrap())).unwrap();
    assert!(first.settings.verify_tls, "an agent cannot turn the certificate check off");

    let http = "### one\nGET https://b.test/one\n\n### two\nDELETE https://b.test/two\n";
    let answer: Value = serde_json::from_str(&over_mcp(&f, Access::Allow, || true, TOOL, &json!({"text": http, "name": "b"})).text).unwrap();
    assert_eq!((&answer["collection"], answer["requests"].as_array().unwrap().len()), (&json!("b"), 2), "{answer}");

    let openapi = json!({"openapi": "3.0.0", "info": {"title": "Pets", "version": "1"}, "servers": [{"url": "https://pets.test"}], "paths": {"/pets": {"get": {"summary": "All pets", "responses": {}}}}});
    let answer: Value = serde_json::from_str(&over_mcp(&f, Access::Allow, || true, TOOL, &text(&openapi)).text).unwrap();
    assert_eq!((&answer["collection"], &answer["format"], &answer["requests"][0]["method"]), (&json!("Pets"), &json!("OpenAPI"), &json!("GET")), "{answer}");
}

#[test]
fn what_cannot_be_imported_leaves_nothing() {
    let f = shop();
    let before = files(&f);
    let many: Vec<_> = (0..501).map(|n| json!({"name": format!("r{n}"), "request": "https://a.test"})).collect();
    let mut large = postman();
    large["item"] = json!(many);
    let environment = json!({"name": "dev", "_postman_variable_scope": "environment", "values": [{"key": "a", "value": "b"}]});
    for (args, why) in [
        (json!({"text": "hello"}), "none of these"),
        (json!({"text": "curl 'https://a.test"}), "quote"),
        (json!({"text": "x".repeat(520 * 1024)}), "at most 512 KB"),
        (text(&large), "at most 500"),
        (text(&environment), "\"collection\""),
        (json!({}), "text"),
    ] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
        assert!(told.failed && told.text.contains(why), "{why}: {}", told.text);
        assert!(files(&f) == before, "{why}");
    }
}

/// The readers undo escapes and join pieces, so what they made is checked as well as the text.
#[test]
fn a_secret_that_only_the_reader_puts_together_is_a_guess() {
    let f = shop();
    let before = files(&f);
    let (start, end) = TOKEN.split_at(TOKEN.len() / 2);
    let mut json = postman();
    json["item"][1]["request"] = json!({"method": "POST", "url": "https://a.test", "body": {"mode": "raw", "raw": "MARK"}});
    let escaped: String = TOKEN.chars().map(|c| format!("\\u{:04x}", c as u32)).collect();
    for args in [json!({"text": json.to_string().replace("MARK", &escaped)}), json!({"text": format!("curl https://a.test -d {start}''{end}")}), text(&json!({"a": TOKEN}))] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
        assert!(told.failed && told.text.contains("Refused") && !told.text.contains(TOKEN), "{args}: {}", told.text);
        assert!(files(&f) == before);
    }
}

#[test]
fn a_reviewed_import_waits_applies_with_its_secrets_and_can_be_undone() {
    let f = shop();
    let before = files(&f);
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    let answer = session.run("1", TOOL, &text(&postman())).unwrap();
    assert!(answer["review"].as_str().unwrap().contains("staged") && files(&f) == before, "{answer}");
    assert!(lines(&journal.lock().unwrap().find(1, "1").unwrap().summary).contains("New collection: shop (2), from Postman"));
    // Later calls of the turn build on it.
    session.run("2", "save_request", &json!({"path": "shop (2)/ping", "request": {"docs": "hi"}})).unwrap();
    let (applied, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(applied == ["1", "2"] && errors.is_empty(), "{errors:?}");
    assert_eq!(f.ws.read_request(&path("shop (2)/ping")).unwrap().docs, "hi");
    let environments = CollectionEnvironments::open(&f.ws, "shop (2)").unwrap();
    assert!(environments.load("shop (2)").unwrap().variables.iter().any(|v| v.value == LITERAL));
    let report = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(report.skipped.is_empty() && files(&f) == before, "{report:?}");
}

#[test]
fn a_name_taken_meanwhile_asks_again() {
    let f = shop();
    let ws = f.ws.clone();
    let take = move || ws.create_folder(&path("shop (2)")).is_ok();
    let told = over_mcp(&f, Access::Ask, take, TOOL, &text(&postman()));
    assert!(told.failed && told.text.contains("changed since you were asked"), "{}", told.text);
    assert!(!f.ws.exists(&path("shop (3)")));
}
