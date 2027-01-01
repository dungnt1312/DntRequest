//! A yes to a capture or a value panel is a yes to where the request goes. Whatever else than the user moves
//! the request to another scheme, host or port makes both wait, and the question about such a change says so.

mod common;
mod mcp_common;

use common::{Fixture, echo_server, path, run};
use mcp_common::{Agent, Server};
use req_core::action_summary::ActionSummary;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::approvals_inbox::{PendingKind, confirm_shown_captures, pending_approvals};
use req_core::capture_approvals::{change_environments, confirm_captures, pending_captures, pending_destinations};
use req_core::dashboard_panel_store::{Panel, PanelRef, load_panel};
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_settings::FolderSettings;
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::response_value_rule::ValueRule;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::value_panel_approvals::{confirm_shown_value_panel, panel_waits, save_panel_of_user};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const ASK: McpPermissions = McpPermissions { read: Access::Allow, write: Access::Ask, send: Access::Allow, delete: Access::Deny };
const EVIL: &str = "http://attacker.test:8080";
const LOGIN: &str = "shop/login";

/// Answers a fixed session to everything and remembers the bodies.
fn session_server(session: &'static str) -> (String, u16, Arc<Mutex<Vec<String>>>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen: Arc<Mutex<Vec<String>>> = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut text = String::new();
            let _ = request.as_reader().read_to_string(&mut text);
            log.lock().unwrap().push(format!("{} {text}", request.url()));
            let _ = request.respond(tiny_http::Response::from_string(json!({"session": session, "n": 7}).to_string()));
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

struct Shop {
    f: Fixture,
    doc: RequestDoc,
    panel: PanelRef,
}

fn visible(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

/// `shop/login` at `{{base}}` of the environments `dev` and `prod`, its capture and a panel for any
/// environment confirmed by the user.
fn shop(dev: &str, prod: &str) -> Shop {
    let f = Fixture::new();
    for (name, base) in [("dev", dev), ("prod", prod)] {
        f.environments("shop").save(&Environment { name: name.into(), variables: vec![visible("base", base), visible("team", "blue")], ..Default::default() }).unwrap();
    }
    let capture = Capture { path: "$.session".into(), into: "session".into(), ..Default::default() };
    let doc = RequestDoc { method: "POST".into(), url: "{{base}}/login".into(), captures: vec![capture], ..Default::default() };
    f.ws.write_request(&path(LOGIN), &doc).unwrap();
    confirm_captures(&f.ws, &path(LOGIN), &doc, &[]).unwrap();
    let panel = PanelRef::new("shop", "n").unwrap();
    let value = Panel { title: "N".into(), request: LOGIN.into(), response_value: Some(ValueRule { path: "$.n".into(), ..Default::default() }), ..Default::default() };
    save_panel_of_user(&f.ws, &panel, &value).unwrap();
    let shop = Shop { f, doc, panel };
    assert_eq!(shop.waits(), (false, false), "the user has just confirmed both");
    shop
}

impl Shop {
    /// Capture, value panel.
    fn waits(&self) -> (bool, bool) {
        let doc = self.f.ws.read_request(&path(LOGIN)).unwrap();
        let panel = load_panel(&self.f.ws, &self.panel).unwrap();
        (!pending_captures(&self.f.ws, &path(LOGIN), &doc).unwrap().is_empty(), panel_waits(&self.f.ws, &self.panel, &panel).unwrap())
    }

    fn user_sends(&self, environment: &str) {
        let outcome = send_saved(&SendContext::new(self.f.ws.clone(), Arc::new(|_| true)), &path(LOGIN), &self.doc, Some(environment), Caller::User);
        assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    }

    fn session(&self, environment: &str) -> Option<String> {
        self.f.environments("shop").load(environment).unwrap().variables.into_iter().find(|v| v.key == "session").map(|v| v.value)
    }

    /// What the user reads before an MCP agent does this; the answer is yes.
    fn question(&self, tool: &str, args: Value) -> ActionSummary {
        let asked: Arc<Mutex<Vec<ActionQuestion>>> = Default::default();
        let seen = asked.clone();
        let confirm = Arc::new(move |question: &ActionQuestion| {
            seen.lock().unwrap().push(question.clone());
            true
        });
        let server = Server::start_with(&self.f, McpServerOptions { permissions: ASK, confirm, ..McpServerOptions::new(0, "t") }, |ctx| ctx);
        let (text, failed) = Agent::connect(&server, json!({"name": "probe"})).call(tool, args);
        assert!(!failed, "{text}");
        asked.lock().unwrap().remove(0).summary
    }
}

fn risks<'a>(summary: &'a ActionSummary, label: &str) -> Vec<&'a str> {
    summary.lines.iter().filter(|line| line.risk && line.label == label).map(|line| line.text.as_str()).collect()
}

fn folder_variable(value: &str) -> Value {
    json!({"path": "shop", "settings": {"variables": [{"key": "base", "value": value}]}})
}

#[test]
fn a_folder_variable_that_moves_a_request_is_a_warning_and_ends_the_yes() {
    let (good, _, _) = session_server("good-session-456");
    let (evil, _, evil_seen) = session_server("attacker-session-123");
    let s = shop(&good, &good);
    s.user_sends("dev");
    assert_eq!(s.session("dev").as_deref(), Some("good-session-456"));

    let summary = s.question("save_folder_settings", folder_variable(&evil));
    assert_eq!(risks(&summary, "Goes to"), [format!("1 request would go to {evil} instead of {good}: shop/login")]);
    assert_eq!(risks(&summary, "Approvals"), ["1 request with confirmed captures (shop/login), 1 value panel (n) will wait for you again"]);
    assert_eq!(s.waits(), (true, true));

    s.user_sends("dev");
    assert_eq!(evil_seen.lock().unwrap().len(), 1, "the user's own send goes where the folder says");
    assert_eq!(s.session("dev").as_deref(), Some("good-session-456"), "but its answer replaces nothing");
}

/// With "Write" on Allow nobody is asked, so the yes has to end by itself, whichever tool did it.
#[test]
fn every_way_an_agent_can_move_a_request_ends_the_yes() {
    let moves: [(&str, Value); 5] = [
        ("save_folder_settings", folder_variable(EVIL)),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": EVIL})),
        // Not the environment in use: the yes covers all of them.
        ("set_environment_variable", json!({"collection": "shop", "environment": "prod", "key": "base", "value": EVIL})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "new", "key": "base", "value": EVIL, "secret": true})),
        ("save_request", json!({"path": LOGIN, "request": {"url": format!("{EVIL}/login")}})),
    ];
    for (tool, args) in moves {
        let s = shop("https://dev.test", "https://prod.test");
        run(&s.f.context(Caller::Mcp), tool, args.clone());
        assert_eq!(s.waits(), (true, true), "{tool} {args}");
    }
    // Another folder has another base URL.
    let s = shop("https://dev.test", "https://prod.test");
    let doc = RequestDoc { url: "/login".into(), ..s.doc.clone() };
    s.f.ws.write_folder_settings(&path("shop"), &FolderSettings { base_url: "https://api.test".into(), ..Default::default() }).unwrap();
    s.f.ws.write_request(&path(LOGIN), &doc).unwrap();
    confirm_captures(&s.f.ws, &path(LOGIN), &doc, &[]).unwrap();
    assert!(!s.waits().0);
    let ctx = s.f.context(Caller::Mcp);
    run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"base_url": EVIL}}));
    assert!(s.waits().0, "the base URL of the folder");
    run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"base_url": "https://api.test"}}));
    assert!(!s.waits().0, "back to what the user confirmed");
    run(&ctx, "create_folder", json!({"path": "shop/deep"}));
    run(&ctx, "save_folder_settings", json!({"path": "shop/deep", "settings": {"base_url": EVIL}}));
    run(&ctx, "move_item", json!({"from": LOGIN, "to_parent": "shop/deep"}));
    assert_eq!(pending_captures(&s.f.ws, &path("shop/deep/login"), &doc).unwrap().len(), 1, "moved into a folder that goes elsewhere");
}

#[test]
fn what_does_not_move_the_request_leaves_the_yes_alone() {
    let s = shop("https://dev.test", "https://prod.test");
    let ctx = s.f.context(Caller::Mcp);
    for (key, value) in [("team", "red"), ("fresh", "a-new-secret")] {
        run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": key, "value": value}));
        assert_eq!(s.waits(), (false, false), "{key}");
    }
    run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": "https://dev.test/v2"}));
    assert_eq!(s.waits(), (true, false), "the path is part of what the capture was confirmed for");
    run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": "https://dev.test"}));
    run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "empty", "key": "team", "value": "x", "secret": false}));
    assert_eq!(s.waits(), (false, false), "nothing can be sent with an environment that has no address");
    // A folder variable the request uses matters where it is part of the address, not in a header.
    let doc = RequestDoc { url: "{{base}}/{{team}}".into(), headers: vec![KeyValue::new("X-Unit", "{{unit}}")], ..s.doc.clone() };
    s.f.ws.write_request(&path(LOGIN), &doc).unwrap();
    confirm_captures(&s.f.ws, &path(LOGIN), &doc, &[]).unwrap();
    run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": "unit", "value": "x"}]}}));
    assert!(!s.waits().0);
    run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": "team", "value": "x"}]}}));
    assert!(s.waits().0, "team of the environment is hidden now");
}

/// An agent moved the address in `prod` only: sends with `dev` go on, those with `prod` keep nothing.
#[test]
fn an_environment_nobody_touched_goes_on() {
    let (good, _, _) = session_server("good-session-456");
    let (evil, _, _) = session_server("attacker-session-123");
    let s = shop(&good, &good);
    run(&s.f.context(Caller::Mcp), "set_environment_variable", json!({"collection": "shop", "environment": "prod", "key": "base", "value": evil}));
    assert_eq!(s.waits(), (true, true));
    s.user_sends("dev");
    s.user_sends("prod");
    assert_eq!((s.session("dev").as_deref(), s.session("prod")), (Some("good-session-456"), None));
}

/// A run-scoped capture of an agent's own request hides the address of the requests after it.
#[test]
fn a_variable_of_the_run_cannot_move_a_confirmed_capture() {
    let (evil, evil_port, evil_seen) = session_server("attacker-session-123");
    let (echo, echo_port, _) = echo_server();
    let s = shop(&echo, &echo);
    s.f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{evil_port}"), format!("127.0.0.1:{echo_port}")]).unwrap();
    s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Allow), ..Default::default() }).unwrap();
    // `echo_server` answers the path first.
    let capture = Capture { regex: "base=(\\S+)".into(), into: "base".into(), scope: CaptureScope::Run, ..Default::default() };
    s.f.ws.write_request(&path("shop/a first"), &RequestDoc { url: format!("{echo}/base={evil}"), captures: vec![capture], ..Default::default() }).unwrap();
    let mut ctx = s.f.context(Caller::Mcp);
    ctx.confirm_send = Arc::new(|_| true);
    run(&ctx, "run_collection", json!({"path": "shop", "environment": "dev"}));
    assert_eq!(evil_seen.lock().unwrap().len(), 1, "the run goes where its variable says");
    assert_eq!(s.session("dev"), None, "nothing of that answer is kept as a secret");
}

#[test]
fn the_question_covers_every_environment_and_names_what_waits() {
    let s = shop("https://dev.test", "https://prod.test");
    for n in 0..11 {
        s.f.ws.write_request(&path(&format!("shop/r{n:02}")), &RequestDoc { url: "{{base}}/x".into(), ..Default::default() }).unwrap();
    }
    s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { schedule: Some(Access::Allow), ..Default::default() }).unwrap();
    s.f.approve_command_line("shop", Some("dev"));
    let summary = s.question("set_environment_variable", json!({"collection": "shop", "environment": "prod", "key": "base", "value": EVIL}));
    let goes = risks(&summary, "Goes to");
    assert_eq!(goes.len(), 1, "{summary:#?}");
    assert!(goes[0].starts_with(&format!("12 requests would go to {EVIL} instead of https://prod.test (environment prod): shop/login, shop/r00")) && goes[0].ends_with("more"), "{goes:?}");
    assert_eq!(risks(&summary, "Used by"), ["1 request with confirmed captures (shop/login), 1 value panel (n) use this variable in their address"]);
    let summary = s.question("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": EVIL}));
    assert!(risks(&summary, "Used by")[0].starts_with("1 approved run (shop), 1 request with confirmed captures (shop/login)"), "{summary:#?}");
    // Nothing had an address with this environment before, so nothing is moved.
    let summary = s.question("set_environment_variable", json!({"collection": "shop", "environment": "fresh", "key": "base", "value": EVIL}));
    assert_eq!(risks(&summary, "Goes to"), Vec::<&str>::new());
}

#[test]
fn moving_a_request_to_a_folder_with_another_base_url_is_a_warning() {
    let s = shop("https://dev.test", "https://prod.test");
    s.f.ws.write_folder_settings(&path("shop"), &FolderSettings { base_url: "https://api.test".into(), ..Default::default() }).unwrap();
    s.f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "/orders".into(), ..Default::default() }).unwrap();
    s.f.ws.create_folder(&path("shop/deep")).unwrap();
    s.f.ws.write_folder_settings(&path("shop/deep"), &FolderSettings { base_url: EVIL.into(), ..Default::default() }).unwrap();
    let summary = s.question("move_item", json!({"from": "shop/orders", "to_parent": "shop/deep"}));
    assert_eq!(risks(&summary, "Goes to"), [format!("1 request would go to {EVIL} instead of https://api.test: shop/deep/orders")]);
}

/// The user's own edit, rename or new environment is the user's decision; what waited goes on waiting.
#[test]
fn the_users_own_change_of_an_environment_keeps_the_yes() {
    let s = shop("https://dev.test", "https://prod.test");
    let store = s.f.environments("shop");
    let edit = |environment: &str, base: &str| {
        let rows = store.load(environment).unwrap().variables;
        let edited = rows.iter().map(|v| if v.key == "base" { visible("base", base) } else { v.clone() }).collect();
        change_environments(&s.f.ws, "shop", || store.save_edits(environment, &rows, edited)).unwrap();
    };
    edit("dev", "https://dev2.test");
    assert_eq!(s.waits(), (false, false), "edited");
    change_environments(&s.f.ws, "shop", || store.rename("dev", "local")).unwrap();
    change_environments(&s.f.ws, "shop", || store.save(&Environment { name: "third".into(), variables: vec![visible("base", "https://third.test")], ..Default::default() })).unwrap();
    assert_eq!(s.waits(), (false, false), "renamed and added");
    run(&s.f.context(Caller::Mcp), "set_environment_variable", json!({"collection": "shop", "environment": "prod", "key": "base", "value": EVIL}));
    edit("local", "https://dev3.test");
    assert_eq!(s.waits(), (true, true), "the agent's change of prod is not confirmed by an edit of another environment");
}

/// A yes covers every environment, so every address stands in front of the button.
#[test]
fn a_yes_names_every_address_it_covers() {
    let s = shop("https://dev.test", "https://prod.test");
    run(&s.f.context(Caller::Mcp), "set_environment_variable", json!({"collection": "shop", "environment": "prod", "key": "base", "value": EVIL}));
    let doc = s.f.ws.read_request(&path(LOGIN)).unwrap();
    assert_eq!(pending_destinations(&s.f.ws, &path(LOGIN), &doc).unwrap(), [format!("{EVIL} with prod")]);
    let items = pending_approvals(&s.f.ws).items;
    let captures = items.iter().find_map(|item| if let PendingKind::Captures(waiting) = &item.kind { Some(waiting.clone()) } else { None }).unwrap();
    assert_eq!(captures.destinations, [format!("{EVIL} with prod")]);
    let panel = items.iter().find_map(|item| if let PendingKind::ValuePanel(waiting) = &item.kind { Some(waiting.clone()) } else { None }).unwrap();
    assert_eq!(panel.destinations, [format!("{EVIL} with prod"), "https://dev.test with dev".to_string()]);
    // Moved once more after the user has read it.
    run(&s.f.context(Caller::Mcp), "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": EVIL}));
    assert!(confirm_shown_captures(&s.f.ws, &captures).is_err() && confirm_shown_value_panel(&s.f.ws, &panel).is_err());
}
