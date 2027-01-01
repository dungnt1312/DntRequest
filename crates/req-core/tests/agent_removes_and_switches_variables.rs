//! `set_variables` removes a variable or switches one on that the user had switched off. A secret that goes, and
//! anything the user had switched off, is asked about in every setting; the rest by the rules of the tool.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{Told, chat, lines, over_mcp};
use common::{Fixture, TOKEN, path, run};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::command_secret::CommandSecret;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_model::RequestDoc;
use serde_json::{Value, json};
use std::sync::Arc;

const TOOL: &str = "set_variables";

fn visible(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

/// `dev`: visible `base` and `region`, secret `token`; `off` and the secret `idle` are switched off.
fn shop() -> Fixture {
    let f = Fixture::new();
    let off = |variable: EnvVar| EnvVar { enabled: false, ..variable };
    let variables = vec![visible("base", "https://api.test"), visible("region", "eu"), EnvVar::new("token", TOKEN), off(visible("off", "x")), off(EnvVar::new("idle", "idle-secret-1"))];
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    f.ws.write_request(&path("shop/list"), &RequestDoc { url: "{{base}}/list".into(), ..Default::default() }).unwrap();
    f
}

fn call(rows: Value) -> Value {
    json!({"collection": "shop", "environment": "dev", "variables": rows})
}

fn row(f: &Fixture, key: &str) -> Option<EnvVar> {
    f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == key)
}

fn set(f: &Fixture, write: Access, yes: bool, rows: Value) -> Told {
    over_mcp(f, write, move || yes, TOOL, &call(rows))
}

#[test]
fn a_visible_variable_goes_without_a_question() {
    let f = shop();
    let told = set(&f, Access::Allow, false, json!([{"key": "region", "remove": true}, {"key": "fresh", "value": "1", "secret": false}]));
    assert!(!told.failed && told.asked.is_empty(), "{}", told.text);
    assert!(row(&f, "region").is_none() && row(&f, "fresh").is_some());
    let out: Value = serde_json::from_str(&told.text).unwrap();
    assert_eq!(out["variables"][0], json!({"key": "region", "removed": true}));
}

#[test]
fn a_secret_goes_only_with_a_yes_and_stays_masked() {
    let f = shop();
    let told = set(&f, Access::Allow, false, json!([{"key": "token", "remove": true}, {"key": "region", "remove": true}]));
    assert!(told.failed && told.asked.len() == 1, "{}", told.text);
    let shown = lines(&told.asked[0]);
    assert!(shown.contains("! Secret: token is removed") && !shown.contains(TOKEN), "{shown}");
    assert!(row(&f, "token").is_some() && row(&f, "region").is_some(), "all or none");
    // One question, not a second one of the tool itself.
    let told = set(&f, Access::Allow, true, json!([{"key": "token", "remove": true}]));
    assert!(!told.failed && told.asked.len() == 1 && row(&f, "token").is_none(), "{}", told.text);
    // It may still be valid at the server, and stand in what comes back.
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &call(json!([{"key": "copy", "value": format!("x {TOKEN}"), "secret": false}])));
    assert!(told.failed && !told.text.contains(TOKEN), "{}", told.text);
}

#[test]
fn a_removed_address_asks_like_a_changed_one() {
    let f = shop();
    let told = set(&f, Access::Allow, false, json!([{"key": "base", "remove": true}]));
    assert!(told.failed && told.asked.len() == 1 && lines(&told.asked[0]).contains("! Goes to:"), "{}", told.text);
    assert!(row(&f, "base").is_some());
}

#[test]
fn what_was_switched_off_is_switched_on_with_a_yes() {
    let f = shop();
    for (key, name) in [("off", "off"), ("idle", "idle")] {
        let on = json!([{"key": key, "enabled": true}]);
        let told = set(&f, Access::Allow, false, on.clone());
        assert!(told.failed && told.asked.len() == 1 && !row(&f, key).unwrap().enabled, "{}", told.text);
        let shown = lines(&told.asked[0]);
        assert!(shown.contains(&format!("! Switched on: {name}")) && !shown.contains("idle-secret-1"), "{shown}");
        let told = set(&f, Access::Allow, true, on);
        assert!(!told.failed && row(&f, key).unwrap().enabled, "{}", told.text);
    }
    assert_eq!(row(&f, "idle").unwrap().value, "idle-secret-1");
    // One that is on already is no change.
    assert!(set(&f, Access::Allow, false, json!([{"key": "off", "enabled": true}])).asked.is_empty());
}

#[test]
fn one_that_is_switched_off_is_removed_with_a_yes() {
    let f = shop();
    let told = set(&f, Access::Allow, false, json!([{"key": "off", "remove": true}]));
    assert!(told.failed && told.asked.len() == 1 && row(&f, "off").is_some(), "{}", told.text);
}

#[test]
fn what_cannot_be_is_refused_and_nobody_is_asked() {
    let f = shop();
    let store = f.environments("shop");
    store.set_variable("dev", "from_command", "", None).unwrap();
    store.save_command("dev", "from_command", CommandSecret { program: "cmd".into(), ..Default::default() }).unwrap();
    for (entry, reason) in [
        (json!({"key": "token", "remove": true, "value": "new-value-1"}), "\"remove\""),
        (json!({"key": "token", "remove": true, "enabled": false}), "\"remove\""),
        (json!({"key": "nothing", "remove": true}), "no variable"),
        (json!({"key": "from_command", "remove": true}), "command"),
        (json!({"key": "from_command", "enabled": true}), "command"),
        (json!({"key": "off", "value": "y"}), "\"enabled\": true"),
        (json!({"key": "token", "remove": "yes"}), "must be true or false"),
    ] {
        let told = set(&f, Access::Allow, true, json!([entry]));
        assert!(told.failed && told.text.contains(reason) && told.asked.is_empty(), "{entry}: {}", told.text);
    }
}

#[test]
fn the_chat_undoes_and_reviews_them() {
    let f = shop();
    let rows = || f.environments("shop").load("dev").unwrap().variables;
    let before = rows();
    let args = call(json!([{"key": "token", "remove": true}, {"key": "off", "enabled": true}]));
    let journal = SharedJournal::default();
    let ctx = ToolContext { confirm_delete: Arc::new(|_| true), ..f.context(Caller::Chat) };
    ChatWriteSession::new(ctx.clone(), false, journal.clone(), 1).run("1", TOOL, &args).unwrap();
    assert!(row(&f, "token").is_none() && row(&f, "off").unwrap().enabled);
    journal.lock().unwrap().undo_turn(1, &f.ws);
    assert_eq!(rows(), before);
    // A no in the chat.
    let refusing = ToolContext { confirm_delete: Arc::new(|_| false), ..ctx };
    assert!(ChatWriteSession::new(refusing, false, journal.clone(), 2).run("2", TOOL, &args).is_err() && rows() == before);

    let journal = SharedJournal::default();
    chat(&f, true, &journal).run("3", TOOL, &args).unwrap();
    assert_eq!(rows(), before);
    let seen = chat(&f, true, &journal).run("4", "read_environment", &json!({"collection": "shop", "environment": "dev"})).unwrap();
    let listed = seen["variables"].as_array().unwrap();
    assert!(listed.iter().any(|v| v["key"] == "off" && v["enabled"] == true) && listed.iter().any(|v| v["key"] == "token"), "a stored secret counts until Apply: {seen}");
    let (applied, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(applied.len() == 1 && errors.is_empty(), "{errors:?}");
    assert!(row(&f, "token").is_none() && row(&f, "off").unwrap().enabled);
}

/// W2: the only environment is the default one, however it came to be.
#[test]
fn the_first_environment_an_agent_makes_is_the_default() {
    for (tool, args) in [
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "a", "value": "1", "secret": false})),
        (TOOL, call(json!([{"key": "a", "value": "1", "secret": false}]))),
    ] {
        let f = Fixture::new();
        let default = || run(&f.context(Caller::Mcp), "list_environments", json!({"collection": "shop"}))["default"].clone();
        let told = over_mcp(&f, Access::Allow, || true, tool, &args);
        assert!(!told.failed && told.asked.is_empty() && default() == "dev", "{}", told.text);
        // A later one changes nothing.
        let mut later = args.clone();
        later["environment"] = json!("staging");
        over_mcp(&f, Access::Allow, || true, tool, &later);
        assert_eq!(default(), "dev");
    }
}

#[test]
fn the_chat_uses_its_first_environment_before_and_after_apply() {
    let f = Fixture::new();
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    session.run("1", TOOL, &call(json!([{"key": "a", "value": "1", "secret": false}]))).unwrap();
    session.run("2", "save_folder_settings", &json!({"path": "shop", "settings": {"docs": "about"}})).unwrap();
    let listed = session.run("3", "list_environments", &json!({"collection": "shop"})).unwrap();
    assert_eq!((&listed["default"], &listed["environments"]), (&json!("dev"), &json!(["dev"])));
    assert_eq!(session.run("4", "read_environment", &json!({"collection": "shop"})).unwrap()["environment"], "dev");
    let (_, errors) = journal.lock().unwrap().apply_all(&f.ws);
    let settings = f.file("shop/collection.json");
    assert!(errors.is_empty() && settings.contains("about") && settings.contains("\"default_environment\": \"dev\""), "{errors:?} {settings}");
    let undone = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(undone.skipped.is_empty() && f.environments("shop").list().unwrap().is_empty(), "{undone:?}");
    let settings = f.file("shop/collection.json");
    assert!(!settings.contains("about") && !settings.contains("dev"), "{settings}");
}
