//! An agent that gives a secret another value: one question to the user in every setting of the "Write" group, and
//! nothing changes without the yes.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN};
use mcp_common::{Agent, Server};
use req_core::action_summary::ActionSummary;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::send_gateway::{QuestionPurpose, SendQuestion};
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const NEW: &str = "rotated-value-1";

struct Setup {
    f: Fixture,
    agent: Agent,
    _server: Server,
    actions: Arc<Mutex<Vec<ActionQuestion>>>,
    replacements: Arc<Mutex<Vec<SendQuestion>>>,
}

/// `meanwhile` runs while a question is open, then `yes` is the answer.
fn setup(write: Access, yes: bool, meanwhile: impl Fn(&Workspace) + Send + Sync + 'static) -> Setup {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    let (actions, replacements): (Arc<Mutex<Vec<ActionQuestion>>>, Arc<Mutex<Vec<SendQuestion>>>) = Default::default();
    let meanwhile = Arc::new(meanwhile);
    let (seen, during, ws) = (actions.clone(), meanwhile.clone(), f.ws.clone());
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        during(&ws);
        yes
    });
    let (seen, ws) = (replacements.clone(), f.ws.clone());
    let permissions = McpPermissions { write, ..Default::default() };
    let server = Server::start_with(&f, McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") }, move |ctx| ToolContext {
        confirm_send: Arc::new(move |question| {
            seen.lock().unwrap().push(question.clone());
            meanwhile(&ws);
            yes
        }),
        ..ctx
    });
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Setup { f, agent, _server: server, actions, replacements }
}

fn set(key: &str, value: &str, secret: Value) -> Value {
    json!({"collection": "shop", "environment": "dev", "key": key, "value": value, "secret": secret})
}

impl Setup {
    fn questions(&self) -> (usize, usize) {
        (self.actions.lock().unwrap().len(), self.replacements.lock().unwrap().len())
    }

    fn value(&self, key: &str) -> String {
        self.f.environments("shop").load("dev").unwrap().vars()[key].clone()
    }
}

fn warning(summary: &ActionSummary) -> &str {
    &summary.lines.iter().find(|line| line.label == "Secret" && line.risk).unwrap_or_else(|| panic!("no warning in {summary:?}")).text
}

#[test]
fn with_write_on_ask_the_informed_question_is_the_only_one() {
    let s = setup(Access::Ask, true, |_| {});
    let (text, failed) = s.agent.call("set_environment_variable", set("token", NEW, Value::Null));
    assert!(!failed, "{text}");
    assert_eq!((s.questions(), s.value("token").as_str()), ((1, 0), NEW));
    let question = s.actions.lock().unwrap()[0].clone();
    // All that "Replace this secret?" says: who, which variable, where, and that the old value is lost.
    assert_eq!(question.client.as_deref(), Some("Cursor"));
    assert!(question.summary.lines.iter().any(|line| line.text == "token in shop › dev, secret variable"), "{question:?}");
    assert_eq!(warning(&question.summary), "token gets another value; the old one is overwritten, and only \"Undo\" brings it back, until the app is closed");
    let shown = format!("{question:?}");
    assert!(!shown.contains(NEW) && !shown.contains(TOKEN), "{shown}");
}

#[test]
fn with_write_on_allow_a_replacement_is_still_asked_about_once() {
    let s = setup(Access::Allow, true, |_| {});
    assert!(!s.agent.call("set_environment_variable", set("token", NEW, Value::Null)).1);
    assert_eq!((s.questions(), s.value("token").as_str()), ((0, 1), NEW));
    assert_eq!(s.replacements.lock().unwrap()[0].purpose, QuestionPurpose::ReplaceSecret { name: "token".into() });
}

#[test]
fn a_no_changes_nothing() {
    for (write, asked) in [(Access::Ask, (1, 0)), (Access::Allow, (0, 1)), (Access::Deny, (0, 0))] {
        let s = setup(write, false, |_| {});
        assert!(s.agent.call("set_environment_variable", set("token", NEW, Value::Null)).1, "{write:?}");
        assert_eq!((s.questions(), s.value("token").as_str()), (asked, TOKEN), "{write:?}");
    }
}

/// The yes was about replacing the value that stood there, not one the user has typed since.
#[test]
fn the_yes_counts_for_the_value_that_was_there() {
    for write in [Access::Ask, Access::Allow] {
        let s = setup(write, true, |ws| {
            CollectionEnvironments::open(ws, "shop").unwrap().set_variable("dev", "token", "typed-by-the-user", None).unwrap();
        });
        let (text, failed) = s.agent.call("set_environment_variable", set("token", NEW, Value::Null));
        assert!(failed && text.contains("changed since you were asked"), "{write:?}: {text}");
        assert_eq!((s.questions().0 + s.questions().1, s.value("token").as_str()), (1, "typed-by-the-user"), "{write:?}");
    }
}

/// A visible variable that becomes a secret, and a secret whose environment file somebody deleted.
#[test]
fn less_plain_replacements_carry_the_warning_too() {
    let s = setup(Access::Ask, true, |_| {});
    assert!(!s.agent.call("set_environment_variable", set("base", "https://b.test", json!(true))).1);
    assert_eq!(s.questions(), (1, 0));
    assert!(warning(&s.actions.lock().unwrap()[0].summary).starts_with("base gets another value and becomes a secret;"));
    std::fs::remove_file(s.f.ws.root().join("shop/environments/dev.env.json")).unwrap();
    assert!(!s.agent.call("set_environment_variable", set("token", NEW, Value::Null)).1);
    assert_eq!(s.questions(), (2, 0));
    assert!(warning(&s.actions.lock().unwrap()[1].summary).starts_with("token gets another value;"));
}

/// No secret is replaced: with "Write" on Allow nobody is asked, as before.
#[test]
fn other_variables_are_not_asked_about_twice_or_at_all() {
    for (write, asked) in [(Access::Ask, (2, 0)), (Access::Allow, (0, 0))] {
        let s = setup(write, true, |_| {});
        assert!(!s.agent.call("set_environment_variable", set("base", "https://b.test", Value::Null)).1);
        assert!(!s.agent.call("set_environment_variable", set("fresh", "fresh-value-1", Value::Null)).1);
        assert_eq!(s.questions(), asked, "{write:?}");
    }
}

/// A request may still hold the old value; the agent that had it replaced must not read it there.
#[test]
fn the_old_value_stays_hidden() {
    let s = setup(Access::Ask, true, |_| {});
    let pasted = req_core::request_model::RequestDoc { docs: format!("use {TOKEN}"), ..Default::default() };
    s.f.ws.write_request(&common::path("shop/pasted"), &pasted).unwrap();
    assert!(!s.agent.call("set_environment_variable", set("token", NEW, Value::Null)).1);
    let (text, failed) = s.agent.call("read_request", json!({"path": "shop/pasted"}));
    assert!(!failed && text.contains("use {{token}}") && !text.contains(TOKEN), "{text}");
}

/// The chat without review: one question as well, and "Undo" brings the value back as the warning says, also when
/// the environment file was gone.
#[test]
fn the_chat_asks_once_and_undo_brings_the_value_back() {
    for file_is_gone in [false, true] {
        chat_replaces_and_undoes(file_is_gone);
    }
}

fn chat_replaces_and_undoes(file_is_gone: bool) {
    let f = Fixture::new();
    f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("token", TOKEN)], ..Default::default() }).unwrap();
    let asked = Arc::new(Mutex::new(0));
    let mut ctx = f.context(Caller::Chat);
    let count = asked.clone();
    ctx.confirm_send = Arc::new(move |_| {
        *count.lock().unwrap() += 1;
        true
    });
    if file_is_gone {
        std::fs::remove_file(f.ws.root().join("shop/environments/dev.env.json")).unwrap();
    }
    let journal = SharedJournal::default();
    let session = ChatWriteSession::new(ctx, false, journal.clone(), 1);
    session.run("1", "set_environment_variable", &set("token", NEW, Value::Null)).unwrap();
    assert_eq!((*asked.lock().unwrap(), f.environments("shop").load("dev").unwrap().vars()["token"].as_str()), (1, NEW));
    journal.lock().unwrap().undo_turn(1, &f.ws);
    assert_eq!(f.environments("shop").load("dev").unwrap().vars()["token"], TOKEN, "file gone: {file_is_gone}");
}
