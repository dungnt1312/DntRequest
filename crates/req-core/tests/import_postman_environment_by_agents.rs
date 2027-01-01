//! `import_collection` with a Postman environment file: every value goes to the vault, the agent gets names only, and
//! values it cannot see count for nothing. Real MCP server, vault and files.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, details, files, lines, over_mcp};
use common::{Fixture, TOKEN, contains};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::SharedJournal;
use req_core::environment_store::{EnvVar, Environment};
use req_core::secret_guess_guard::{MAX_HITS, is_locked, take_alerts, unlock_agents};
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard, PoisonError};

const TOOL: &str = "import_collection";
const SESSION: &str = "session-value-55e1";

/// Alerts are taken by whoever asks first.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f
}

fn environment(name: &str, values: Value) -> Value {
    json!({"collection": "shop", "text": json!({"id": "1", "name": name, "values": values, "_postman_variable_scope": "environment"}).to_string()})
}

/// `token` has the value the user's own secret has.
fn staging() -> Value {
    environment(
        "staging",
        json!([
            {"key": "host", "value": "https://staging.test", "type": "default", "enabled": true},
            {"key": "token", "value": TOKEN, "type": "secret", "enabled": true},
            {"key": "session", "value": SESSION, "enabled": false},
            {"key": "pin", "value": "123"}, {"key": "later", "value": ""},
            {"key": "oauth_access_token", "value": "mine-12345"}, {"key": "two words", "value": "word-12345"}
        ]),
    )
}

fn assert_staging(f: &Fixture, name: &str) {
    let found = f.environments("shop").load(name).unwrap().variables;
    let rows: Vec<_> = found.iter().map(|v| (v.key.as_str(), v.value.as_str(), v.secret, v.enabled)).collect();
    assert_eq!(rows, [("host", "https://staging.test", true, true), ("token", TOKEN, true, true), ("session", SESSION, true, false), ("later", "", true, true)]);
    let written = files(f);
    for value in [TOKEN, SESSION, "https://staging.test", "word-12345", "mine-12345"] {
        assert!(!written.values().any(|content| contains(content, value)), "{value} is in the vault only");
    }
}

#[test]
fn every_value_becomes_a_secret_and_only_names_are_told() {
    let _one = alone();
    let f = shop();
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &staging());
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    let (lines, details) = (lines(&told.asked[0]), details(&told.asked[0]));
    assert!(lines.contains("New environment: staging of collection shop") && lines.contains("New secrets: 3: host, session, token"), "{lines}");
    assert!(lines.contains("at least 4 characters: pin") && lines.contains("fills in this name itself: oauth_access_token") && lines.contains("name of a variable: two words") && lines.contains("fill in: later"), "{lines}");
    let everything = format!("{lines}{details}{}", told.text);
    for value in [TOKEN, SESSION, "staging.test", "\"123\"", "word-12345", "mine-12345"] {
        assert!(!everything.contains(value), "{value}: {everything}");
    }
    let answer: Value = serde_json::from_str(&told.text).unwrap();
    assert_eq!((&answer["collection"], &answer["environments"], &answer["secrets_stored"]), (&json!("shop"), &json!(["staging"]), &json!(["host", "session", "token"])), "{answer}");
    assert!(answer["notes"].to_string().contains("pin"), "{answer}");
    assert_staging(&f, "staging");
    // Neither the default environment nor anything else of the collection is another one.
    assert_eq!(f.environments("shop").load("dev").unwrap().variables.len(), 2);
    assert!(!f.file("shop/collection.json").contains("staging"));
}

/// A second one of the name, also when only the vault still knows it.
#[test]
fn a_taken_name_gets_a_number() {
    let _one = alone();
    let f = shop();
    for wanted in ["staging", "staging (2)"] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &staging());
        assert!(!told.failed && told.asked.is_empty(), "{}", told.text);
        assert_staging(&f, wanted);
    }
    std::fs::remove_file(f.ws.root().join("shop/environments/staging (2).env.json")).unwrap();
    assert!(over_mcp(&f, Access::Allow, || true, TOOL, &staging()).text.contains("staging (3)"));
}

#[test]
fn values_are_no_guesses_but_everything_else_is_checked() {
    let _one = alone();
    let f = shop();
    let pins: Vec<String> = (0..MAX_HITS + 3).map(|i| format!("77{i}1")).collect();
    let variables = pins.iter().enumerate().map(|(i, pin)| EnvVar::new(format!("pin{i}"), pin)).collect();
    f.environments("shop").save(&Environment { name: "pins".into(), variables, ..Default::default() }).unwrap();
    let row = |key: &str, value: &str| json!({"key": key, "value": value});
    let all = |change: char| pins.iter().enumerate().map(|(i, pin)| row(&format!("k{i}"), &pin.replace('1', &change.to_string()))).collect::<Vec<_>>();
    let known = over_mcp(&f, Access::Allow, || true, TOOL, &environment("a", json!(all('1'))));
    let unknown = over_mcp(&f, Access::Allow, || true, TOOL, &environment("a", json!(all('8'))));
    assert!(!known.failed && known.text.replace("\"a\"", "") == unknown.text.replace("\"a (2)\"", ""), "the answer must not tell: {} {}", known.text, unknown.text);
    assert!(!is_locked(&f.ws, Caller::Mcp));
    let _ = take_alerts();
    let mut in_other_field = environment("b", json!([{"key": "x", "value": "value-1", "description": TOKEN}]));
    for args in [environment(TOKEN, json!([])), environment("b", json!([row(TOKEN, "value-1")])), in_other_field.clone(), environment("b", json!([{"key": "x", "value": [TOKEN]}]))] {
        unlock_agents(f.ws.root());
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
        assert!(told.failed && told.text.contains("Refused") && !told.text.contains(TOKEN), "{args}: {}", told.text);
        assert_eq!(take_alerts().into_iter().filter(|alert| alert.root == f.ws.root()).count(), 1, "it counts");
    }
    // A collection is no way around it: there the values are looked at as before.
    in_other_field["text"] = json!(json!({"info": {"name": "x", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}, "item": [], "values": [{"key": "a", "value": TOKEN}]}).to_string());
    in_other_field.as_object_mut().unwrap().remove("collection");
    assert!(over_mcp(&f, Access::Allow, || true, TOOL, &in_other_field).text.contains("Refused"));
    unlock_agents(f.ws.root());
}

#[test]
fn it_needs_a_collection_that_exists_and_a_yes() {
    let _one = alone();
    let f = shop();
    let before = files(&f);
    let mut without = staging();
    without.as_object_mut().unwrap().remove("collection");
    let mut elsewhere = staging();
    elsewhere["collection"] = json!("nowhere");
    let curl = json!({"collection": "shop", "text": "curl https://a.test"});
    for (args, why) in [(without, "\"collection\""), (elsewhere, "collection not found"), (curl, "for a Postman environment only")] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
        assert!(told.failed && told.text.contains(why), "{why}: {}", told.text);
    }
    assert!(over_mcp(&f, Access::Ask, || false, TOOL, &staging()).text.contains("refused by the user"));
    assert!(over_mcp(&f, Access::Deny, || true, TOOL, &staging()).failed);
    assert!(files(&f) == before && f.environments("shop").list().unwrap() == ["dev"]);
}

#[test]
fn a_reviewed_one_waits_applies_and_can_be_undone() {
    let _one = alone();
    let f = shop();
    let before = files(&f);
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    let answer = session.run("1", TOOL, &staging()).unwrap();
    assert!(answer["review"].is_string() && files(&f) == before && f.environments("shop").list().unwrap() == ["dev"], "{answer}");
    let shown = lines(&journal.lock().unwrap().find(1, "1").unwrap().summary);
    assert!(shown.contains("New secrets: 3: host, session, token") && !format!("{answer}{shown}").contains(SESSION), "{shown}");
    let (applied, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(applied == ["1"] && errors.is_empty(), "{errors:?}");
    assert_staging(&f, "staging");
    let report = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(report.skipped.is_empty() && files(&f) == before, "{report:?}");
}
