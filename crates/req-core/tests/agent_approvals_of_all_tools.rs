//! "Agent approvals" and the tools that came beside it: hooks, captures, panels, checks, variables and environments an agent
//! writes with any of them go through the setting, are listed while it is on Allow, and wait or are asked about while it is on
//! Ask. What no setting covers is asked about with everything on Allow. Real MCP server, gateway, vault and files.

mod common;
mod mcp_common;

use common::{Fixture, Seen, TOKEN, echo_server, path};
use mcp_common::{Agent, Server};
use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer};
use req_core::api_tool_registry::ToolContext;
use req_core::approvals_inbox::{PendingItem, PendingKind, pending_approvals, revoke_let_through};
use req_core::caller_policy::{Access, CallerPolicy};
use req_core::collection_settings::CollectionSettings;
use req_core::dashboard_panel_store::PanelRef;
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};
use req_core::request_model::RequestDoc;
use req_core::schedule_approvals::approval_needed;
use req_core::schedule_runner::JobId;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const HOOK: &str = "request.headers.set('X-By', 'agent')";

struct Setup {
    f: Fixture,
    seen: Seen,
    agent: Agent,
    _server: Server,
    /// The action and `session_group` of each question; every one gets a no.
    asked: Arc<Mutex<Vec<(String, Option<ToolGroup>)>>>,
}

fn visible(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

fn setup(approvals: AgentApprovals, permissions: McpPermissions) -> Setup {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.set_approvals(approvals);
    f.shop_dev(&base, port);
    let mut dev = f.environments("shop").load("dev").unwrap();
    dev.variables.extend([EnvVar { enabled: false, ..visible("off", "x") }, EnvVar::new("spare", "spare-secret-1")]);
    f.environments("shop").save(&dev).unwrap();
    f.environments("shop").save(&Environment { name: "other".into(), variables: vec![visible("base", "https://other.test")], ..Default::default() }).unwrap();
    f.environments("shop").save(&Environment { name: "live".into(), variables: vec![visible("base", "https://live.test")], production: true, ..Default::default() }).unwrap();
    CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = Some("dev".into())).unwrap();
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders".into(), ..Default::default() }).unwrap();
    let asked: Arc<Mutex<Vec<_>>> = Default::default();
    let (of_action, of_send) = (asked.clone(), asked.clone());
    let confirm = Arc::new(move |question: &ActionQuestion| {
        of_action.lock().unwrap().push((question.action.clone(), question.session_group));
        false
    });
    let options = McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") };
    let server = Server::start_with(&f, options, move |ctx| ToolContext {
        confirm_send: Arc::new(move |question| {
            of_send.lock().unwrap().push((format!("{:?}", question.purpose), None));
            false
        }),
        // As in the app: the gate of the server has asked.
        confirm_delete: Arc::new(|_| true),
        ..ctx
    });
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Setup { f, seen, agent, _server: server, asked }
}

fn relaxed() -> Setup {
    setup(AgentApprovals::RELAXED, McpPermissions::default())
}

/// Nothing but the setting can stop a write.
fn strict() -> Setup {
    setup(AgentApprovals::STRICT, McpPermissions::default())
}

impl Setup {
    fn done(&self, tool: &str, args: Value) -> Value {
        let (text, failed) = self.agent.call(tool, args.clone());
        assert!(!failed, "{tool} {args}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    /// The user is asked, says no, and nothing is done.
    fn refused(&self, tool: &str, args: Value) {
        let (text, failed) = self.agent.call(tool, args.clone());
        assert!(failed && text.contains("refused by the user"), "{tool} {args}: {text}");
        assert_eq!(self.take_asked().len(), 1, "{tool} {args}");
    }

    fn take_asked(&self) -> Vec<(String, Option<ToolGroup>)> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    fn items(&self) -> Vec<PendingItem> {
        let inbox = pending_approvals(&self.f.ws);
        assert_eq!(inbox.problems, Vec::<String>::new());
        inbox.items
    }

    fn allowed(&self) -> Vec<String> {
        self.items().iter().filter(|item| item.allowed.is_some()).map(|item| item.what.clone()).collect()
    }

    fn row(&self, what: &str) -> PendingItem {
        self.items().into_iter().find(|item| item.what.contains(what)).unwrap_or_else(|| panic!("{what}: {:?}", self.items()))
    }

    fn variable(&self, key: &str) -> Option<EnvVar> {
        self.f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == key)
    }

    fn environments(&self) -> Vec<String> {
        self.f.environments("shop").list().unwrap()
    }

    fn default_environment(&self) -> Option<String> {
        CollectionSettings::load_or_create(&self.f.ws, "shop").unwrap().default_environment
    }
}

fn variables(rows: Value) -> Value {
    json!({"collection": "shop", "environment": "dev", "variables": rows})
}

fn environment(more: Value) -> Value {
    let mut args = json!({"collection": "shop"});
    args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    args
}

/// A script and a capture, written with each tool that can.
fn write_scripts(s: &Setup) {
    let request = json!({"url": "{{base}}/x", "hooks": {"before": HOOK}, "captures": [{"from": "body", "path": "$.token", "into": "session"}]});
    s.done("save_request", json!({"path": "shop/first", "request": request}));
    s.done("save_request", json!({"path": "shop/copy", "copy_from": "shop/first"}));
    s.done("save_requests", json!({"requests": [{"path": "shop/many/one", "request": request}, {"path": "shop/many/two", "copy_from": "shop/first"}]}));
    s.done("save_folder_settings", json!({"path": "shop/many", "settings": {"hooks": {"before": "request.headers.set('X-Folder', 'agent')"}}}));
}

const WRITTEN: [&str; 4] = ["shop/first", "shop/copy", "shop/many/one", "shop/many/two"];

#[test]
fn a_script_and_a_capture_count_whichever_tool_wrote_them() {
    let s = relaxed();
    write_scripts(&s);
    for at in WRITTEN {
        s.done("send_request", json!({"path": at, "environment": "dev"}));
    }
    assert!(s.seen.lock().unwrap().iter().all(|got| got.to_lowercase().contains("x-by: agent")), "{:?}", s.seen.lock().unwrap());
    let of = |wanted: fn(&PendingKind) -> bool| s.items().iter().filter(|item| wanted(&item.kind) && item.allowed.is_some()).count();
    assert_eq!((of(|kind| matches!(kind, PendingKind::Hook(_))), of(|kind| matches!(kind, PendingKind::Captures(_)))), (5, 4));
    assert_eq!((pending_approvals(&s.f.ws).decisions(), s.take_asked()), (0, vec![]));

    let s = strict();
    write_scripts(&s);
    for at in WRITTEN {
        let (text, failed) = s.agent.call("send_request", json!({"path": at, "environment": "dev"}));
        assert!(failed && text.contains("waiting"), "{at}: {text}");
    }
    assert!(s.seen.lock().unwrap().is_empty() && s.allowed().is_empty());
    assert_eq!(pending_approvals(&s.f.ws).decisions(), 9);
}

#[test]
fn a_check_and_a_panel_start_by_the_setting_and_only_where_schedules_may_send() {
    let check = json!({"path": "shop/orders", "every_minutes": 5, "environment": "dev"});
    let panel = |name: &str| json!({"collection": "shop", "name": name, "request": "shop/orders", "environment": "dev", "refresh_minutes": 5, "extract": {"value": "$.total"}});
    let state = |s: &Setup| s.done("list_scheduled_checks", json!({}))["checks"][0]["state"].clone();
    let jobs = [JobId::Check("shop/orders".into()), JobId::Panel(PanelRef::new("shop", "sum").unwrap())];
    let waits = |s: &Setup| jobs.iter().filter(|job| approval_needed(&s.f.ws, job).is_some()).count();

    let s = relaxed();
    assert_eq!(s.done("save_scheduled_check", check.clone())["needs_approval"], false);
    s.done("save_dashboard_panel", panel("total"));
    // A panel that got another name, and a check that was changed.
    assert_eq!(s.done("save_dashboard_panel", json!({"collection": "shop", "name": "sum", "rename_from": "total"}))["needs_approval"], false);
    assert_eq!(s.done("save_scheduled_check", json!({"path": "shop/orders", "every_minutes": 7, "environment": "dev"}))["needs_approval"], false);
    assert_eq!((waits(&s), state(&s), s.allowed().len()), (0, json!("approved"), 2));
    // Schedules are refused in production, whatever the setting says.
    s.f.trusted("shop").set_environment_policy("dev", true, CallerPolicy { mcp: Some(Access::Allow), ..Default::default() }).unwrap();
    assert_eq!((waits(&s), state(&s)), (2, json!("waiting_for_approval")));
    s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy::default()).unwrap();

    revoke_let_through(&s.f.ws, &s.row("Scheduled check")).unwrap();
    revoke_let_through(&s.f.ws, &s.row("sum")).unwrap();
    assert_eq!(waits(&s), 2);
    // Neither another name for the panel nor a new start shakes that off.
    s.done("save_dashboard_panel", json!({"collection": "shop", "name": "again", "rename_from": "sum"}));
    let deleted = s.done("delete_entry", json!({"kind": "check", "path": "shop/orders"}));
    s.done("restore_item", json!({"trash_id": deleted["trash_id"]}));
    assert!(approval_needed(&s.f.ws, &JobId::Panel(PanelRef::new("shop", "again").unwrap())).is_some() && approval_needed(&s.f.ws, &jobs[0]).is_some());

    let s = strict();
    assert_eq!(s.done("save_scheduled_check", check)["needs_approval"], true);
    assert_eq!(s.done("save_dashboard_panel", panel("sum"))["needs_approval"], true);
    assert_eq!((waits(&s), s.allowed().len()), (2, 0));
}

#[test]
fn secrets_and_what_was_switched_off_follow_the_kind_new_value_of_a_secret() {
    let calls = [
        (json!([{"key": "token", "value": "rotated-value-1"}]), "New value of the secret token"),
        (json!([{"key": "off", "enabled": true}]), "Variable off switched on"),
        (json!([{"key": "spare", "remove": true}]), "Secret spare removed"),
    ];
    let s = relaxed();
    for (rows, what) in &calls {
        s.done("set_variables", variables(rows.clone()));
        let row = s.row(what);
        let shown = format!("{row:?}");
        assert!(row.allowed.is_some() && row.why.contains("Cursor") && !shown.contains(TOKEN) && !shown.contains("rotated-value-1") && !shown.contains("spare-secret-1"), "{shown}");
    }
    assert_eq!((s.take_asked(), s.allowed().len()), (vec![], 3));
    assert!(s.variable("off").unwrap().enabled && s.variable("spare").is_none() && s.variable("token").unwrap().value == "rotated-value-1");

    // Revoked: asked about, for a removal too, and under another name of the environment.
    revoke_let_through(&s.f.ws, &s.row("token")).unwrap();
    s.refused("set_variables", variables(json!([{"key": "token", "remove": true}])));
    s.done("save_environment", environment(json!({"name": "dev", "rename_to": "stage"})));
    s.refused("set_variables", json!({"collection": "shop", "environment": "stage", "variables": [{"key": "token", "value": "rotated-value-2"}]}));

    let s = strict();
    for (rows, _) in &calls {
        s.refused("set_variables", variables(rows.clone()));
    }
    assert!(s.allowed().is_empty() && !s.variable("off").unwrap().enabled && s.variable("spare").is_some() && s.variable("token").unwrap().value == TOKEN);
}

/// Each of the two kinds counts for its own part of one call.
#[test]
fn a_call_of_two_kinds_needs_both() {
    let both = variables(json!([{"key": "base", "value": "https://moved.test", "secret": false}, {"key": "off", "enabled": true}]));
    for kind in [ApprovalKind::SecretValues, ApprovalKind::MovedRequests] {
        let s = setup(AgentApprovals::RELAXED.with(kind, DefaultAnswer::Ask), McpPermissions::default());
        s.refused("set_variables", both.clone());
        assert!(s.allowed().is_empty() && !s.variable("off").unwrap().enabled);
    }
    let s = relaxed();
    s.done("set_variables", both);
    assert_eq!((s.take_asked(), s.allowed().len()), (vec![], 2));
}

fn spec(server: &str) -> String {
    json!({"openapi": "3.0.0", "info": {"title": "Pets", "version": "1"}, "servers": [{"url": server, "description": "Main"}], "paths": {"/pets": {"get": {"summary": "All pets", "responses": {}}}}}).to_string()
}

#[test]
fn another_server_by_an_update_a_default_or_a_name_follows_the_kind_another_server() {
    let update = json!({"text": spec("https://moved.test"), "update": "Pets"});
    let default = environment(json!({"name": "other", "default": true}));
    let rename = environment(json!({"name": "other", "rename_to": "third"}));
    let s = relaxed();
    s.done("import_collection", json!({"text": spec("https://pets.test")}));
    s.done("import_collection", update.clone());
    s.done("save_environment", default.clone());
    s.done("save_environment", rename.clone());
    assert_eq!((s.take_asked(), s.allowed().len(), s.default_environment().as_deref()), (vec![], 3, Some("third")));
    let row = s.row("Update Pets");
    assert!(row.why.contains("https://moved.test"), "{row:?}");
    assert!(s.row("Make other the default").why.contains("https://other.test"));
    // It counts for the collection.
    revoke_let_through(&s.f.ws, &row).unwrap();
    s.refused("import_collection", json!({"text": spec("https://third.test"), "update": "Pets"}));
    s.done("save_environment", environment(json!({"name": "dev", "default": true})));

    let s = strict();
    s.done("import_collection", json!({"text": spec("https://pets.test")}));
    for (tool, args) in [("import_collection", update), ("save_environment", default), ("save_environment", rename)] {
        s.refused(tool, args);
    }
    assert_eq!((s.allowed().len(), s.default_environment().as_deref(), s.environments().len()), (0, Some("dev"), 3));
}

#[test]
fn what_no_setting_covers_is_asked_about_with_everything_on_allow() {
    let s = relaxed();
    s.refused("delete_entry", environment(json!({"kind": "environment", "name": "other"})));
    s.refused("save_environment", environment(json!({"name": "live", "rename_to": "prod"})));
    assert_eq!(s.environments(), ["dev", "live", "other"]);
    // The user has switched the certificate check off: every way to another server is asked about.
    let mut doc = s.f.ws.read_request(&path("shop/orders")).unwrap();
    doc.settings.verify_tls = false;
    s.f.ws.write_request(&path("shop/orders"), &doc).unwrap();
    s.refused("save_environment", environment(json!({"name": "other", "default": true})));
    s.refused("set_variables", variables(json!([{"key": "base", "value": "https://moved.test", "secret": false}])));
    s.refused("set_variables", variables(json!([{"key": "base", "remove": true}])));
    s.done("import_collection", json!({"text": spec("https://pets.test")}));
    let mut pet = s.f.ws.read_request(&path("Pets/All pets")).unwrap();
    pet.settings.verify_tls = false;
    s.f.ws.write_request(&path("Pets/All pets"), &pet).unwrap();
    s.refused("import_collection", json!({"text": spec("https://moved.test"), "update": "Pets"}));
    assert!(s.allowed().is_empty() && s.default_environment().as_deref() == Some("dev"));
    // A copied script is an agent's, a host nobody allowed is still blocked.
    s.done("save_request", json!({"path": "shop/away", "request": {"url": "https://evil.test/x", "headers": [{"key": "X-T", "value": "{{token}}"}]}}));
    assert!(s.agent.call("send_request", json!({"path": "shop/away", "environment": "dev"})).0.contains("Blocked"));
}

/// On Ask a question offers "Allow for this session" when that would end the questions of its kind; on Allow it never does.
#[test]
fn the_session_button_is_offered_only_where_it_helps() {
    let asking = McpPermissions { write: Access::Ask, delete: Access::Ask, ..Default::default() };
    let moved = json!({"path": "shop/orders", "request": {"url": "https://moved.test/orders"}});
    let calls = [
        ("create_folder", json!({"path": "shop/new"}), Some(ToolGroup::Write), Some(ToolGroup::Write)),
        ("save_request", moved.clone(), None, Some(ToolGroup::Write)),
        ("set_variables", variables(json!([{"key": "token", "value": "rotated-value-1"}])), None, Some(ToolGroup::Write)),
        ("set_variables", variables(json!([{"key": "spare", "remove": true}])), None, Some(ToolGroup::Write)),
        ("set_variables", variables(json!([{"key": "off", "enabled": true}])), None, Some(ToolGroup::Write)),
        ("save_environment", environment(json!({"name": "live", "rename_to": "prod"})), None, None),
        ("delete_entry", environment(json!({"kind": "environment", "name": "other"})), None, None),
        ("delete_item", json!({"path": "shop/orders"}), Some(ToolGroup::Delete), Some(ToolGroup::Delete)),
    ];
    let (strict, relaxed) = (setup(AgentApprovals::STRICT, asking), setup(AgentApprovals::RELAXED, asking));
    for (tool, args, in_strict, in_relaxed) in calls {
        for (s, wanted) in [(&strict, in_strict), (&relaxed, in_relaxed)] {
            assert!(s.agent.call(tool, args.clone()).1, "{tool}");
            assert_eq!(s.take_asked().iter().map(|(_, group)| *group).collect::<Vec<_>>(), [wanted], "{tool} {args}");
        }
    }
    let on_allow = self::strict();
    assert!(on_allow.agent.call("save_request", moved).1);
    assert_eq!(on_allow.take_asked()[0].1, None);
}
