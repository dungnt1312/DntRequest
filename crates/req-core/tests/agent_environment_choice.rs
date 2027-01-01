//! Which environment an agent's call uses, and that the user is asked about exactly that one: `dev` (the
//! collection's default) and `prod` go to two different local servers, so a request at the wrong one shows.

mod common;
mod mcp_common;

use common::{Fixture, Seen, echo_server, path, run, run_error};
use mcp_common::{Agent, Server};
use req_core::action_summary::ActionSummary;
use req_core::agent_environment_choice::{AgentEnvironments, PanelEnvironment};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::collection_settings::CollectionSettings;
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::panel_environment_choices::{choice_for, remember_choice, rename_choice};
use req_core::project_ref::ProjectRef;
use req_core::request_model::RequestDoc;
use req_core::send_gateway::SendQuestion;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct Shop {
    f: Fixture,
    dev: (String, Seen),
    prod: (String, Seen),
}

fn set_default(ws: &Workspace, name: Option<&str>) {
    CollectionSettings::update(ws, "shop", |settings| settings.default_environment = name.map(String::from)).unwrap();
}

fn shop() -> Shop {
    let ((dev, dev_port, dev_seen), (prod, prod_port, prod_seen)) = (echo_server(), echo_server());
    let f = Fixture::new();
    f.shop_dev(&dev, dev_port);
    f.also_allow(prod_port);
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", &prod) }];
    f.environments("shop").save(&Environment { name: "prod".into(), variables, ..Default::default() }).unwrap();
    set_default(&f.ws, Some("dev"));
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders".into(), ..Default::default() }).unwrap();
    Shop { f, dev: (dev, dev_seen), prod: (prod, prod_seen) }
}

fn panel(choice: PanelEnvironment) -> AgentEnvironments {
    let mut environments = AgentEnvironments::default();
    // Another spelling of the same folder.
    environments.set("Shop", choice);
    environments
}

fn chosen(name: &str) -> PanelEnvironment {
    PanelEnvironment::Chosen(name.into())
}

impl Shop {
    fn chat(&self, environments: AgentEnvironments) -> ToolContext {
        ToolContext { environments, ..self.f.context(Caller::Chat) }
    }

    /// Requests that arrived at (dev, prod).
    fn arrived(&self) -> (usize, usize) {
        (self.dev.1.lock().unwrap().len(), self.prod.1.lock().unwrap().len())
    }
}

fn orders() -> Value {
    json!({"path": "shop/orders"})
}

#[test]
fn the_panel_wins_over_the_collection_default() {
    let s = shop();
    let ctx = s.chat(panel(chosen("prod")));
    assert_eq!(run(&ctx, "send_request", orders())["environment"], "prod");
    let inline = json!({"collection": "shop", "request": {"url": "{{base}}/inline"}});
    assert_eq!(run(&ctx, "send_request", inline)["environment"], "prod");
    assert_eq!(s.arrived(), (0, 2));
    // The call itself comes first.
    assert_eq!(run(&ctx, "send_request", json!({"path": "shop/orders", "environment": "dev"}))["environment"], "dev");
    assert_eq!(s.arrived(), (1, 2));
}

#[test]
fn no_environment_chosen_is_not_the_default() {
    let s = shop();
    let ctx = s.chat(panel(PanelEnvironment::NoneChosen));
    run_error(&ctx, "send_request", orders());
    assert_eq!(s.arrived(), (0, 0), "{{{{base}}}} has no value without an environment");
    let plain = json!({"collection": "shop", "request": {"url": format!("{}/plain", s.dev.0)}});
    assert_eq!(run(&ctx, "send_request", plain)["environment"], Value::Null);
    assert!(run_error(&ctx, "read_environment", json!({"collection": "shop"})).contains("no environment selected"));
}

#[test]
fn a_collection_the_panel_never_showed_uses_its_default() {
    let s = shop();
    let mut environments = AgentEnvironments::default();
    environments.set("other", chosen("prod"));
    assert_eq!(run(&s.chat(environments), "send_request", orders())["environment"], "dev");
    assert_eq!(s.arrived(), (1, 0));
}

#[test]
fn a_deleted_panel_environment_fails_the_call() {
    let s = shop();
    let ctx = s.chat(panel(chosen("staging")));
    for (tool, args) in [("send_request", orders()), ("run_collection", json!({"path": "shop"})), ("list_cookies", json!({"collection": "shop"})), ("clear_cookies", json!({"collection": "shop"})), ("read_environment", json!({"collection": "shop"}))] {
        let error = run_error(&ctx, tool, args);
        assert!(error.contains("staging"), "{tool}: {error}");
    }
    assert_eq!(s.arrived(), (0, 0));
}

#[test]
fn panels_that_disagree_need_a_name() {
    let s = shop();
    let ctx = s.chat(panel(PanelEnvironment::Ambiguous(vec!["dev".into(), "prod".into()])));
    for (tool, args) in [("send_request", orders()), ("run_collection", json!({"path": "shop"})), ("list_cookies", json!({"collection": "shop"}))] {
        let error = run_error(&ctx, tool, args);
        assert!(error.contains("dev, prod") && error.contains("\"environment\""), "{tool}: {error}");
    }
    assert_eq!(s.arrived(), (0, 0));
    assert_eq!(run(&ctx, "send_request", json!({"path": "shop/orders", "environment": "prod"}))["environment"], "prod");
    assert_eq!(s.arrived(), (0, 1));
}

#[test]
fn send_run_and_cookies_use_the_same_environment() {
    let s = shop();
    for (environments, name) in [(panel(chosen("prod")), "prod"), (AgentEnvironments::default(), "dev")] {
        let ctx = s.chat(environments);
        let of = |tool: &str, args: Value| run(&ctx, tool, args)["environment"].clone();
        let collection = || json!({"collection": "shop"});
        let used = [of("send_request", orders()), of("run_collection", json!({"path": "shop"})), of("list_cookies", collection()), of("clear_cookies", collection()), of("read_environment", collection())];
        assert!(used.iter().all(|used| used == name), "{name}: {used:?}");
    }
    assert_eq!(s.arrived(), (2, 2));
    let listed = run(&s.chat(panel(chosen("PROD"))), "list_environments", json!({"collection": "shop"}));
    assert_eq!((&listed["active"], &listed["default"]), (&json!("prod"), &json!("dev")));
}

/// An MCP agent whose every call is asked about, with what the user read.
struct Asking {
    agent: Agent,
    _server: Server,
    actions: Arc<Mutex<Vec<ActionQuestion>>>,
    sends: Arc<Mutex<Vec<SendQuestion>>>,
}

/// `meanwhile` runs while the question about the call is open; every answer is yes.
fn asking(s: &Shop, environments: AgentEnvironments, meanwhile: impl Fn(&Workspace) + Send + Sync + 'static) -> Asking {
    for name in ["dev", "prod"] {
        let policy = CallerPolicy { mcp: Some(Access::Ask), ..Default::default() };
        s.f.trusted("shop").set_environment_policy(name, false, policy).unwrap();
    }
    let (actions, sends): (Arc<Mutex<Vec<ActionQuestion>>>, Arc<Mutex<Vec<SendQuestion>>>) = Default::default();
    let (seen, seen_sends, ws) = (actions.clone(), sends.clone(), s.f.ws.clone());
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        meanwhile(&ws);
        true
    });
    let permissions = McpPermissions { read: Access::Allow, write: Access::Ask, send: Access::Ask, delete: Access::Ask };
    let server = Server::start_with(&s.f, McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") }, move |ctx| ToolContext {
        environments,
        confirm_send: Arc::new(move |question| {
            seen_sends.lock().unwrap().push(question.clone());
            true
        }),
        ..ctx
    });
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Asking { agent, _server: server, actions, sends }
}

fn line<'a>(summary: &'a ActionSummary, label: &str) -> &'a str {
    &summary.lines.iter().find(|line| line.label == label).unwrap_or_else(|| panic!("no line {label}: {summary:#?}")).text
}

#[test]
fn the_question_shows_the_address_the_send_goes_to() {
    let s = shop();
    let a = asking(&s, panel(chosen("prod")), |_| {});
    let inline = |environment: Value| json!({"collection": " shop ", "environment": environment, "request": {"url": "{{base}}/inline"}});
    let named = json!({"path": "shop/orders", "environment": " dev "});
    let calls = [(orders(), &s.prod.0, "prod", "prod"), (inline(Value::Null), &s.prod.0, "prod", "prod"), (named, &s.dev.0, "dev", "dev (the panel uses prod)"), (inline(json!("dev")), &s.dev.0, "dev", "dev (the panel uses prod)")];
    for (args, address, environment, shown) in calls {
        let (text, failed) = a.agent.call("send_request", args.clone());
        assert!(!failed, "{args}: {text}");
        let (action, send) = (a.actions.lock().unwrap().pop().unwrap(), a.sends.lock().unwrap().pop().unwrap());
        assert_eq!((line(&action.summary, "Goes to"), line(&action.summary, "Environment")), (address.as_str(), shown), "{args}");
        assert!(send.details.destination.ends_with(address.trim_start_matches("http")), "{args}: {}", send.details.destination);
        assert_eq!((send.environment.as_deref(), send.environment_text().as_str()), (Some(environment), shown), "{args}");
        assert_eq!((action.project, send.project), (Some(ProjectRef::of(&s.f.ws)), ProjectRef::of(&s.f.ws)));
    }
    assert_eq!(s.arrived(), (2, 2));
    // What a saved request would go to is said for the panel's environment as well.
    a.agent.call("save_request", json!({"path": "shop/new", "request": {"url": "{{base}}/new"}}));
    assert_eq!(line(&a.actions.lock().unwrap().pop().unwrap().summary, "Goes to"), s.prod.0);
}

#[test]
fn the_question_about_a_run_names_its_environment() {
    let s = shop();
    let a = asking(&s, panel(chosen("prod")), |_| {});
    for (args, shown) in [(json!({"path": "shop"}), "prod"), (json!({"path": "shop", "environment": "dev"}), "dev (the panel uses prod)")] {
        let (text, failed) = a.agent.call("run_collection", args);
        assert!(!failed, "{text}");
        assert_eq!(line(&a.actions.lock().unwrap().pop().unwrap().summary, "Environment"), shown);
        assert_eq!(a.sends.lock().unwrap().pop().unwrap().environment_text(), shown);
    }
    assert_eq!(s.arrived(), (1, 1));
}

#[test]
fn without_an_environment_the_question_says_none() {
    let s = shop();
    let a = asking(&s, panel(PanelEnvironment::NoneChosen), |_| {});
    a.agent.call("send_request", orders());
    let summary = a.actions.lock().unwrap().pop().unwrap().summary;
    assert_eq!((line(&summary, "Environment"), line(&summary, "Goes to")), ("no environment", "{{base}}"));
    assert_eq!(s.arrived(), (0, 0));
}

/// The plain yes still works while the panel has no choice, and one about the old default is void.
#[test]
fn a_default_changed_while_asking_voids_the_yes() {
    let s = shop();
    let a = asking(&s, AgentEnvironments::default(), |_| {});
    let (text, failed) = a.agent.call("send_request", orders());
    assert!(!failed, "{text}");
    assert_eq!(s.arrived(), (1, 0));
    drop(a);

    let s = shop();
    // Both go to the same place, so nothing but the environment is different.
    s.f.environments("shop").set_variable("prod", "base", &s.dev.0, None).unwrap();
    let a = asking(&s, AgentEnvironments::default(), |ws| set_default(ws, Some("prod")));
    let (text, failed) = a.agent.call("send_request", orders());
    assert!(failed && text.contains("changed since you were asked"), "{text}");
    assert_eq!((s.arrived(), a.sends.lock().unwrap().len()), ((0, 0), 0));
}

/// The policy of the environment that is really used decides.
#[test]
fn the_policy_is_that_of_the_panels_environment() {
    let s = shop();
    s.f.trusted("shop").set_environment_policy("prod", true, CallerPolicy { chat: Some(Access::Deny), ..Default::default() }).unwrap();
    assert!(run_error(&s.chat(panel(chosen("prod"))), "send_request", orders()).contains("Denied"));
    assert_eq!(s.arrived(), (0, 0));
}

fn choices(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    pairs.iter().map(|(collection, name)| (collection.to_string(), name.to_string())).collect()
}

/// R4-3: git or the Explorer renamed the folder `shop` to `Shop`; the panel remembered prod before.
#[test]
fn a_collection_renamed_in_letter_case_uses_what_the_panel_shows() {
    let s = shop();
    let mut remembered = choices(&[("shop", "prod")]);
    assert_eq!(choice_for(&remembered, "Shop").unwrap(), "prod");
    remember_choice(&mut remembered, "Shop", "dev".into());
    assert_eq!(remembered, choices(&[("Shop", "dev")]));
    for name in ["shop/orders", "Shop/orders"] {
        assert_eq!(run(&s.chat(AgentEnvironments::of_choices(&remembered)), "send_request", json!({"path": name}))["environment"], "dev");
    }
    assert_eq!(s.arrived(), (2, 0));
    rename_choice(&mut remembered, "shop", "store");
    assert_eq!(remembered, choices(&[("store", "dev")]));
}

/// As an older version may have saved it.
#[test]
fn two_spellings_that_disagree_send_nothing() {
    let s = shop();
    let saved = choices(&[("Shop", "dev"), ("shop", "prod")]);
    let ctx = s.chat(AgentEnvironments::of_choices(&saved));
    let error = run_error(&ctx, "send_request", orders());
    assert!(error.contains("dev") && error.contains("prod") && error.contains("\"environment\" argument"), "{error}");
    assert_eq!(s.arrived(), (0, 0));
    // The panel shows the exact one; two that agree are one.
    assert_eq!((choice_for(&saved, "Shop").unwrap(), choice_for(&saved, "shop").unwrap()), (&"dev".to_string(), &"prod".to_string()));
    let agree = s.chat(AgentEnvironments::of_choices(&choices(&[("Shop", "dev"), ("shop", "dev")])));
    assert_eq!(run(&agree, "send_request", orders())["environment"], "dev");
}