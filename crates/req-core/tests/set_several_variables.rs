//! `set_variables`: many variables in one call and one question, by the rules of the tool for a single one, and all of
//! them or none.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN};
use mcp_common::{Agent, Server};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::command_secret::CommandSecret;
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::secret_guess_guard::{GUESS_REFUSED, unlock_agents};
use req_core::send_gateway::{QuestionPurpose, SendQuestion};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const NEW: &str = "rotated-value-1";
const OTHER: &str = "another-long-secret-value";

struct Setup {
    f: Fixture,
    agent: Agent,
    _server: Server,
    actions: Arc<Mutex<Vec<ActionQuestion>>>,
    replacements: Arc<Mutex<Vec<SendQuestion>>>,
}

/// `shop` / `dev`: visible `base`, secrets `token`, `other` and `pin`, and `off`, which the user switched off.
fn setup(write: Access, yes: bool) -> Setup {
    let f = Fixture::new();
    let visible = |key: &str, value: &str| EnvVar { secret: false, ..EnvVar::new(key, value) };
    let variables = vec![visible("base", "https://api.shop.test"), EnvVar::new("token", TOKEN), EnvVar::new("other", OTHER), EnvVar::new("pin", "4821"), EnvVar { enabled: false, ..visible("off", "x") }];
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let (actions, replacements): (Arc<Mutex<Vec<ActionQuestion>>>, Arc<Mutex<Vec<SendQuestion>>>) = Default::default();
    let (seen, asked) = (actions.clone(), replacements.clone());
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        yes
    });
    let permissions = McpPermissions { write, ..Default::default() };
    let server = Server::start_with(&f, McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") }, move |ctx| ToolContext {
        confirm_send: Arc::new(move |question| {
            asked.lock().unwrap().push(question.clone());
            yes
        }),
        ..ctx
    });
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Setup { f, agent, _server: server, actions, replacements }
}

impl Setup {
    fn set(&self, variables: Value) -> (String, bool) {
        self.agent.call("set_variables", json!({"collection": "shop", "environment": "dev", "variables": variables}))
    }

    fn questions(&self) -> (usize, usize) {
        (self.actions.lock().unwrap().len(), self.replacements.lock().unwrap().len())
    }

    fn rows(&self) -> Vec<EnvVar> {
        self.f.environments("shop").load("dev").unwrap().variables
    }

    fn row(&self, key: &str) -> EnvVar {
        self.rows().into_iter().find(|v| v.key == key).unwrap_or_else(|| panic!("no {key}"))
    }
}

#[test]
fn several_are_set_by_the_rules_of_a_single_one() {
    let s = setup(Access::Allow, false);
    let (text, failed) = s.set(json!([
        {"key": "base", "value": "https://b.test"},
        {"key": "fresh", "value": "fresh-value-1"},
        {"key": "seen", "value": "hello", "secret": false},
        {"key": "to_fill_in"},
        {"key": "later", "value": "l", "secret": false, "enabled": false},
    ]));
    assert!(!failed && !text.contains("fresh-value-1") && !text.contains("hello"), "{text}");
    let out: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((&out["environment"], &out["created_environment"], &out["variables"][1]), (&json!("dev"), &json!(false), &json!({"key": "fresh", "secret": true, "enabled": true, "created": true})));
    assert_eq!(out["variables"][0]["created"], false);
    assert_eq!(s.row("base"), EnvVar { secret: false, ..EnvVar::new("base", "https://b.test") });
    assert_eq!(s.row("fresh"), EnvVar::new("fresh", "fresh-value-1"));
    assert_eq!(s.row("to_fill_in"), EnvVar::new("to_fill_in", ""));
    assert_eq!(s.row("later"), EnvVar { secret: false, enabled: false, ..EnvVar::new("later", "l") });
    assert_eq!((s.questions(), s.row("token").value.as_str()), ((0, 0), TOKEN));
}

#[test]
fn one_that_is_not_possible_stops_all() {
    let bad = [
        (json!({"key": "token", "secret": false}), "only the user can turn that off"),
        (json!({"key": "off", "value": "y"}), "switched off"),
        (json!({"key": "off", "secret": true}), "switched off"),
        (json!({"key": "fresh", "value": "2"}), "twice"),
        (json!({"key": " ", "value": "2"}), "name is empty"),
        (json!({"key": "a b{{", "value": "2"}), ""),
        (json!({"key": "x", "value": 5}), "variables[1]"),
        (json!({"key": "x", "value": "1", "secret": "no"}), "must be true or false"),
        (json!({"value": "1"}), "variables[1]"),
        (json!({"key": "token", "value": "{{token}}"}), "is how the secret is shown"),
    ];
    for write in [Access::Allow, Access::Ask] {
        let s = setup(write, true);
        let before = s.rows();
        for (entry, reason) in &bad {
            let (text, failed) = s.set(json!([{"key": "fresh", "value": "fresh-value-1"}, entry]));
            assert!(failed && text.contains(reason), "{entry}: {text}");
        }
        assert!(s.set(json!([])).1 && s.set(json!("x")).1);
        assert_eq!((s.rows(), s.questions().1), (before, 0), "{write:?}");
        // Without a question under Allow; under Ask the user reads that it would fail, as with every tool.
        let asked = s.actions.lock().unwrap();
        assert_eq!(asked.len(), if write == Access::Ask { bad.len() + 2 } else { 0 });
        assert!(asked.iter().all(|question| question.summary.lines.iter().any(|line| line.label == "Would fail")));
    }
}

#[test]
fn a_command_secret_is_refused_with_all_others() {
    let s = setup(Access::Allow, true);
    let store = s.f.environments("shop");
    store.set_variable("dev", "from_command", "", None).unwrap();
    store.save_command("dev", "from_command", CommandSecret { program: "cmd".into(), ..Default::default() }).unwrap();
    let (text, failed) = s.set(json!([{"key": "fresh", "value": "fresh-value-1"}, {"key": "from_command", "value": "2"}]));
    assert!(failed && text.contains("command"), "{text}");
    assert!(!s.rows().iter().any(|v| v.key == "fresh") && s.questions() == (0, 0));
}

#[test]
fn at_most_a_hundred() {
    let s = setup(Access::Allow, true);
    let many = |n: usize| -> Value { (0..n).map(|i| json!({"key": format!("v{i}"), "value": "x", "secret": false})).collect() };
    let (text, failed) = s.set(many(101));
    assert!(failed && text.contains("at most 100") && s.rows().len() == 5, "{text}");
    assert!(!s.set(many(100)).1 && s.rows().len() == 105);
}

#[test]
fn one_question_lists_every_variable_and_no_secret_value() {
    let s = setup(Access::Ask, true);
    let (text, failed) = s.set(json!([
        {"key": "token", "value": NEW},
        {"key": "other", "value": "rotated-value-2"},
        {"key": "base", "value": "https://b.test"},
        {"key": "fresh", "value": "fresh-value-1"},
    ]));
    assert!(!failed, "{text}");
    assert_eq!((s.questions(), s.row("token").value.as_str(), s.row("other").value.as_str()), ((1, 0), NEW, "rotated-value-2"));
    let question = s.actions.lock().unwrap()[0].clone();
    let warned: Vec<&str> = question.summary.lines.iter().filter(|line| line.label == "Secret" && line.risk).map(|line| line.text.as_str()).collect();
    assert!(warned.len() == 2 && warned[0].starts_with("token gets another value") && warned[1].starts_with("other gets another value"), "{warned:?}");
    let shown = format!("{question:?}");
    for part in ["4 variables in shop › dev: 1 new, 3 changed", "token: secret variable, value not shown", "fresh: new secret variable, value not shown", "https://api.shop.test → https://b.test"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    for secret in [NEW, TOKEN, OTHER, "rotated-value-2", "fresh-value-1"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn under_allow_all_replaced_secrets_are_in_one_question() {
    for yes in [true, false] {
        let s = setup(Access::Allow, yes);
        let (text, failed) = s.set(json!([{"key": "fresh", "value": "fresh-value-1"}, {"key": "token", "value": NEW}, {"key": "base", "secret": true}, {"key": "other", "enabled": false}]));
        assert_eq!((failed, s.questions()), (!yes, (0, 1)), "{text}");
        let names = ["token", "base", "other"].map(String::from).to_vec();
        assert_eq!(s.replacements.lock().unwrap()[0].purpose, QuestionPurpose::ReplaceSecrets { names });
        let now = (s.row("token").value == NEW, s.row("base").secret, s.row("other").enabled, s.rows().iter().any(|v| v.key == "fresh"));
        assert_eq!(now, if yes { (true, true, false, true) } else { (false, false, true, false) });
    }
}

#[test]
fn the_group_write_decides() {
    let s = setup(Access::Deny, true);
    assert!(s.set(json!([{"key": "fresh", "value": "fresh-value-1"}])).1 && s.questions() == (0, 0));
    assert!(!s.rows().iter().any(|v| v.key == "fresh"));
}

/// A secret of the user may be stored as one, but goes nowhere it could be read; the refusal does not say which entry.
#[test]
fn known_secrets_are_let_in_as_secrets_only() {
    let s = setup(Access::Allow, true);
    let (text, failed) = s.set(json!([{"key": "copy", "value": TOKEN}, {"key": "copy2", "value": OTHER}]));
    assert!(!failed && !text.contains("secret_note"), "{text}");
    let (text, failed) = s.set(json!([{"key": "p1", "value": "4820"}, {"key": "p2", "value": "4821"}, {"key": "p3", "value": "4822"}]));
    assert!(!failed && text.contains("so it counted like a refused call. 4 more"), "{text}");
    let note = serde_json::from_str::<Value>(&text).unwrap()["secret_note"].as_str().unwrap().to_string();
    assert!(["p1", "p2", "pin", "4821"].iter().all(|part| !note.contains(part)), "{note}");
    for entry in [json!({"key": "v", "value": TOKEN, "secret": false}), json!({"key": TOKEN, "value": "x"})] {
        let (text, failed) = s.set(json!([{"key": "a", "value": "1"}, entry]));
        assert!(failed && text.contains(&format!("{GUESS_REFUSED} It is in the argument /variables. ")) && !text.contains("token"), "{text}");
    }
    unlock_agents(s.f.ws.root());
}

/// The chat keeps them for review as one change, and undoes them as one.
#[test]
fn the_chat_reviews_and_undoes_them_together() {
    let s = setup(Access::Allow, true);
    let args = json!({"collection": "shop", "environment": "dev", "variables": [{"key": "token", "value": NEW}, {"key": "fresh", "value": "fresh-value-1"}]});
    let before = s.rows();
    let journal = SharedJournal::default();
    let ctx = ToolContext { confirm_send: Arc::new(|_| true), ..s.f.context(Caller::Chat) };
    let review = ChatWriteSession::new(ctx.clone(), true, journal.clone(), 1);
    let staged = review.run("1", "set_variables", &args).unwrap();
    assert_eq!((&staged["saved"], &staged["variables"], s.rows()), (&json!(false), &json!(["token", "fresh"]), before.clone()));
    assert!(review.run("2", "set_variables", &json!({"collection": "shop", "environment": "dev", "variables": [{"key": "off", "value": "1"}]})).is_err());

    let direct = ChatWriteSession::new(ctx, false, journal.clone(), 2);
    direct.run("3", "set_variables", &args).unwrap();
    assert_eq!((s.row("token").value.as_str(), s.row("fresh").value.as_str()), (NEW, "fresh-value-1"));
    journal.lock().unwrap().undo_turn(2, &s.f.ws);
    assert_eq!(s.rows(), before);
}
