//! `save_environment`: an agent makes, copies and renames environments and chooses the default one. A copy never has a
//! secret, a rename takes everything along that knows the name but no yes of the user, and what changes for the user's
//! own requests is asked about in every setting. Real MCP server, vault and files.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, details, lines, over_mcp};
use common::{Fixture, TOKEN, path, run};
use req_core::api_tool_registry::ToolContext;
use req_core::capture_approvals::rename_environment_of_user;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::collection_settings::CollectionSettings;
use req_core::command_secret::CommandSecret;
use req_core::dashboard_panel_store::{Panel, PanelRef, load_panel, save_panel};
use req_core::environment_moves::{EnvironmentMove, take_environment_moves};
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_model::RequestDoc;
use req_core::response_value_rule::ValueRule;
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::JobId;
use req_core::scheduled_check_store::{ScheduledCheck, find_check, save_check};
use req_core::value_panel_approvals::{panel_waits, save_panel_of_user};
use serde_json::{Value, json};
use std::sync::Arc;

const TOOL: &str = "save_environment";

fn visible(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

/// `dev` (the default) and the production environment `live`; the request `shop/list`.
fn shop() -> Fixture {
    let f = Fixture::new();
    let environment = |name: &str, base: &str, production| {
        let variables = vec![visible("base", base), EnvVar::new("token", TOKEN), EnvVar { enabled: false, ..visible("off", "x") }];
        let policy = CallerPolicy { mcp: Some(Access::Allow), schedule: Some(Access::Allow), ..Default::default() };
        f.environments("shop").save(&Environment { name: name.into(), variables, production, policy }).unwrap();
    };
    environment("dev", "https://dev.test", false);
    environment("live", "https://live.test", true);
    CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = Some("dev".into())).unwrap();
    f.ws.write_request(&path("shop/list"), &RequestDoc { url: "{{base}}/list".into(), ..Default::default() }).unwrap();
    f
}

fn call(more: Value) -> Value {
    let mut args = json!({"collection": "shop"});
    args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    args
}

fn default_of(f: &Fixture) -> Option<String> {
    CollectionSettings::load_or_create(&f.ws, "shop").unwrap().default_environment
}

fn names(f: &Fixture) -> Vec<String> {
    f.environments("shop").list().unwrap()
}

#[test]
fn a_new_one_is_empty_and_the_first_is_the_default() {
    let f = Fixture::new();
    for (name, is_default) in [("dev", true), ("test", false)] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &call(json!({"name": name})));
        assert!(!told.failed && told.asked.is_empty(), "{}", told.text);
        let out: Value = serde_json::from_str(&told.text).unwrap();
        assert_eq!((&out["created"], &out["default"], &out["environment"]), (&json!(true), &json!(is_default), &json!(name)));
    }
    assert_eq!((names(&f), default_of(&f).as_deref()), (vec!["dev".to_string(), "test".into()], Some("dev")));
    let again = over_mcp(&f, Access::Allow, || true, TOOL, &call(json!({"name": "DEV"})));
    assert!(again.failed && again.text.contains("exists already"), "{}", again.text);
}

#[test]
fn a_copy_has_names_of_secrets_only_and_stays_a_production_environment() {
    let f = shop();
    let store = f.environments("shop");
    store.set_variable("live", "from_command", "", None).unwrap();
    store.save_command("live", "from_command", CommandSecret { program: "cmd".into(), ..Default::default() }).unwrap();
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &call(json!({"name": "live 2", "copy_from": "live"})));
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    let shown = format!("{}{}{}", lines(&told.asked[0]), details(&told.asked[0]), told.text);
    assert!(shown.contains("Production: yes") && shown.contains("base: https://live.test") && shown.contains("Secrets: 2: token, from_command, without a value") && !shown.contains(TOKEN), "{shown}");
    let copy = store.load("live 2").unwrap();
    let rows: Vec<_> = copy.variables.iter().map(|v| (v.key.as_str(), v.value.as_str(), v.secret, v.enabled)).collect();
    assert_eq!(rows, [("base", "https://live.test", false, true), ("token", "", true, true), ("off", "x", false, false), ("from_command", "", true, true)]);
    assert_eq!((copy.production, copy.policy), (true, CallerPolicy::default()), "not what the user allowed for the other one");
    assert_eq!((store.load("live").unwrap().variables[1].value.as_str(), default_of(&f).as_deref()), (TOKEN, Some("dev")));
    for (args, reason) in [(json!({"name": "dev", "copy_from": "live"}), "exists already"), (json!({"name": "x", "copy_from": "nothing"}), "environment not found: nothing"), (json!({"name": "a/b"}), "/")] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &call(args));
        assert!(told.failed && told.text.contains(reason) && told.asked.is_empty(), "{}", told.text);
    }
}

#[test]
fn another_default_is_asked_about_in_every_setting() {
    let f = shop();
    for args in [json!({"name": "live", "default": true}), json!({"name": "fresh", "default": true})] {
        let told = over_mcp(&f, Access::Allow, || false, TOOL, &call(args));
        assert!(told.failed && told.asked.len() == 1 && default_of(&f).as_deref() == Some("dev") && names(&f).len() == 2, "{}", told.text);
        assert!(lines(&told.asked[0]).contains("! Default environment: "), "{}", lines(&told.asked[0]));
    }
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &call(json!({"name": "live", "default": true})));
    let shown = lines(&told.asked[0]);
    assert!(shown.contains("live instead of dev") && shown.contains("! Production: live") && shown.contains("https://live.test instead of https://dev.test"), "{shown}");
    assert!(!told.failed && default_of(&f).as_deref() == Some("live"));
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &call(json!({"name": "live", "default": true})));
    assert!(told.failed && told.asked.is_empty() && told.text.contains("the default already"), "{}", told.text);
    assert!(over_mcp(&f, Access::Allow, || true, TOOL, &call(json!({"name": "live", "default": false}))).failed);
}

/// A panel that sends, one that reads responses, a check: all of `dev`, all approved.
fn with_schedules(f: &Fixture) -> (JobId, JobId, PanelRef) {
    let id = |name: &str| PanelRef::new("shop", name).unwrap();
    let panel = Panel { title: "orders".into(), request: "shop/list".into(), environment: Some("dev".into()), refresh_minutes: Some(5), ..Default::default() };
    save_panel(&f.ws, &id("orders"), &panel).unwrap();
    let rule = ValueRule { path: "$.total".into(), ..Default::default() };
    save_panel_of_user(&f.ws, &id("total"), &Panel { refresh_minutes: None, response_value: Some(rule), ..panel }).unwrap();
    save_check(&f.ws, ScheduledCheck { request: "shop/list".into(), folder: false, environment: Some("dev".into()), every_minutes: 5, expect_status: 200 }).unwrap();
    let jobs = (JobId::Panel(id("orders")), JobId::Check("shop/list".into()));
    for job in [&jobs.0, &jobs.1] {
        prepare_approval(&f.ws, job).unwrap().commit(&f.ws).unwrap();
        assert_eq!(approval_needed(&f.ws, job), None);
    }
    assert!(!panel_waits(&f.ws, &id("total"), &load_panel(&f.ws, &id("total")).unwrap()).unwrap());
    (jobs.0, jobs.1, id("total"))
}

fn environments_named(f: &Fixture) -> [Option<String>; 4] {
    let panel = |name: &str| load_panel(&f.ws, &PanelRef::new("shop", name).unwrap()).unwrap().environment;
    [panel("orders"), panel("total"), find_check(&f.ws, &path("shop/list")).unwrap().environment, default_of(f)]
}

#[test]
fn a_rename_takes_secrets_panels_checks_and_the_default_along_but_no_yes() {
    let f = shop();
    let (panel, check, value_panel) = with_schedules(&f);
    let args = call(json!({"name": "dev", "rename_to": "staging"}));
    let told = over_mcp(&f, Access::Allow, || false, TOOL, &args);
    assert!(told.failed && told.asked.len() == 1 && names(&f) == ["dev", "live"], "{}", told.text);
    let shown = lines(&told.asked[0]);
    assert!(shown.contains("Renames: dev → staging") && shown.contains("Changes too: 2 panels (orders, total), 1 scheduled check (shop/list)") && shown.contains("! Approvals: 2 approved schedules"), "{shown}");
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
    assert!(!told.failed && told.text.contains("waits for the user again"), "{}", told.text);
    let now = f.environments("shop").load("staging").unwrap();
    assert_eq!((names(&f), now.variables[1].value.as_str(), now.policy.mcp), (vec!["live".to_string(), "staging".into()], TOKEN, Some(Access::Allow)));
    assert_eq!(environments_named(&f), [(); 4].map(|()| Some("staging".to_string())));
    assert!(approval_needed(&f.ws, &panel).is_some() && approval_needed(&f.ws, &check).is_some());
    assert!(panel_waits(&f.ws, &value_panel, &load_panel(&f.ws, &value_panel).unwrap()).unwrap(), "an agent renews no yes");
    let moves: Vec<_> = take_environment_moves().into_iter().filter(|moved| moved.root == f.ws.root()).collect();
    assert_eq!(moves, [EnvironmentMove { root: f.ws.root().into(), collection: "shop".into(), from: "dev".into(), to: Some("staging".into()) }]);
    for (to, reason) in [("live", "exists already"), ("LIVE", "exists already"), ("a/b", "/")] {
        assert!(over_mcp(&f, Access::Allow, || true, TOOL, &call(json!({"name": "staging", "rename_to": to}))).text.replace("already exists", "exists already").contains(reason), "{to}");
    }
}

/// The user's own click: the same, and value panels keep their yes.
#[test]
fn the_users_rename_takes_them_along_too() {
    let f = shop();
    let (panel, _, value_panel) = with_schedules(&f);
    rename_environment_of_user(&f.ws, "shop", "dev", "staging").unwrap();
    assert_eq!(environments_named(&f), [(); 4].map(|()| Some("staging".to_string())));
    assert!(!panel_waits(&f.ws, &value_panel, &load_panel(&f.ws, &value_panel).unwrap()).unwrap());
    assert!(approval_needed(&f.ws, &panel).is_some());
}

#[test]
fn a_name_the_vault_still_knows_is_not_taken() {
    let f = shop();
    std::fs::remove_file(f.ws.root().join("shop/environments/live.env.json")).unwrap();
    for args in [json!({"name": "live"}), json!({"name": "dev", "rename_to": "live"})] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &call(args));
        assert!(told.failed && told.asked.is_empty(), "{}", told.text);
    }
    assert_eq!(f.trusted("shop").environment_policy("live"), (true, CallerPolicy { mcp: Some(Access::Allow), schedule: Some(Access::Allow), ..Default::default() }));
}

#[test]
fn the_chat_undoes_all_of_it() {
    let f = shop();
    with_schedules(&f);
    let journal = SharedJournal::default();
    let ctx = ToolContext { confirm_delete: Arc::new(|_| true), ..f.context(Caller::Chat) };
    let session = ChatWriteSession::new(ctx, false, journal.clone(), 1);
    session.run("1", TOOL, &call(json!({"name": "dev", "rename_to": "staging"}))).unwrap();
    session.run("2", TOOL, &call(json!({"name": "copy", "copy_from": "staging", "default": true}))).unwrap();
    assert_eq!((names(&f).len(), default_of(&f).as_deref()), (3, Some("copy")));
    let report = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(report.skipped.is_empty(), "{report:?}");
    assert_eq!((names(&f), environments_named(&f)), (vec!["dev".to_string(), "live".into()], [(); 4].map(|()| Some("dev".to_string()))));
    assert_eq!(f.environments("shop").load("dev").unwrap().variables[1].value, TOKEN);
}

/// With review on, "Apply" is the yes: nothing is written, and nothing is asked, before.
#[test]
fn the_chat_reviews_them() {
    let f = shop();
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    session.run("1", TOOL, &call(json!({"name": "copy", "copy_from": "live"}))).unwrap();
    session.run("2", "set_variables", &json!({"collection": "shop", "environment": "copy", "variables": [{"key": "more", "value": "1", "secret": false}]})).unwrap();
    let read = session.run("3", "read_environment", &json!({"collection": "shop", "environment": "copy"})).unwrap();
    assert!(read["production"] == true && read["variables"].as_array().unwrap().len() == 4, "{read}");
    session.run("4", TOOL, &call(json!({"name": "copy", "default": true}))).unwrap();
    session.run("5", "save_folder_settings", &json!({"path": "shop", "settings": {"docs": "about"}})).unwrap();
    session.run("6", TOOL, &call(json!({"name": "dev", "rename_to": "staging"}))).unwrap();
    for (tool, args) in [("set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": "a", "value": "1"}]})), (TOOL, call(json!({"name": "other"})))] {
        let error = format!("{:#}", session.run("7", tool, &args).unwrap_err());
        assert!(error.contains("applied or discarded"), "{error}");
    }
    assert_eq!((names(&f), default_of(&f).as_deref()), (vec!["dev".to_string(), "live".into()], Some("dev")));
    let (applied, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(applied.len() == 5 && errors.is_empty(), "{errors:?}");
    assert_eq!((names(&f), default_of(&f).as_deref()), (vec!["copy".to_string(), "live".into(), "staging".into()], Some("copy")));
    assert!(f.file("shop/collection.json").contains("about") && f.environments("shop").load("copy").unwrap().production);
}

#[test]
fn a_changed_environment_makes_the_yes_void() {
    let f = shop();
    let store = f.environments("shop");
    let told = over_mcp(&f, Access::Ask, move || store.set_variable("live", "base", "https://new.test", None).is_ok(), TOOL, &call(json!({"name": "copy", "copy_from": "live"})));
    assert!(told.failed && told.text.contains("changed since") && names(&f).len() == 2, "{}", told.text);
    let _ = run(&f.context(Caller::Mcp), "list_environments", json!({"collection": "shop"}));
}
