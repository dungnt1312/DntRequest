//! `delete_entry`: examples, panels, checks and environments. An environment is asked about in every setting, what is
//! lost is said, and what was hidden because of it stays hidden. Real MCP server, vault, files, sends and cookies.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{Told, lines};
use common::{Fixture, TOKEN, path};
use mcp_common::{Agent, Server};
use req_core::api_tool_registry::ToolContext;
use req_core::capture_approvals::confirm_captures;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::collection_settings::CollectionSettings;
use req_core::cookie_jar_store::CookieJarStore;
use req_core::dashboard_panel_store::{Panel, PanelRef, load_panel, save_panel};
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::RequestDoc;
use req_core::response_examples_store::list_examples;
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::JobId;
use req_core::scheduled_check_store::{ScheduledCheck, list_checks, save_check};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const TOOL: &str = "delete_entry";
const COOKIE: &str = "cookie-of-the-server-9";

/// A new token with every answer, and a cookie.
fn server() -> (String, u16) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for (at, request) in server.incoming_requests().enumerate() {
            let body = json!({"token": format!("login-value-{at}-Zq81")}).to_string();
            let cookie = tiny_http::Header::from_bytes("Set-Cookie", format!("sid={COOKIE}; Path=/")).unwrap();
            let _ = request.respond(tiny_http::Response::from_string(body).with_header(cookie));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

fn user_sends(f: &Fixture, at: &str) {
    let doc = f.ws.read_request(&path(at)).unwrap();
    let sent = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| false)), &path(at), &doc, Some("dev"), Caller::User);
    assert!(matches!(sent, SendOutcome::Sent { .. }), "{sent:?}");
}

/// `dev` (default) with a captured secret `session` and a cookie, `test`, and `live` (production); one of everything else.
fn shop() -> Fixture {
    let (base, port) = server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let visible = |value: &str| EnvVar { secret: false, ..EnvVar::new("base", value) };
    f.environments("shop").save(&Environment { name: "test".into(), variables: vec![visible(&base)], ..Default::default() }).unwrap();
    f.environments("shop").save(&Environment { name: "live".into(), variables: vec![visible("https://live.test")], production: true, ..Default::default() }).unwrap();
    CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = Some("dev".into())).unwrap();
    let capture = Capture { path: "$.token".into(), into: "session".into(), scope: CaptureScope::Environment, ..Default::default() };
    let login = RequestDoc { url: "{{base}}/login".into(), captures: vec![capture], ..Default::default() };
    f.ws.write_request(&path("shop/login"), &login).unwrap();
    confirm_captures(&f.ws, &path("shop/login"), &login, &[]).unwrap();
    user_sends(&f, "shop/login");
    assert!(f.environments("shop").load("dev").unwrap().variables.iter().any(|v| v.key == "session" && v.secret && v.value.starts_with("login-value")));
    let example = f.ws.root().join("shop/login.examples");
    std::fs::create_dir_all(&example).unwrap();
    let text = json!({"label": "ok", "saved_at_ms": 1, "request": login, "response": {"status": 200, "status_text": "OK", "headers": [], "body": "{}", "truncated": false, "size_bytes": 2, "elapsed_ms": 1}});
    std::fs::write(example.join("ok.json"), text.to_string()).unwrap();
    let panel = Panel { title: "orders".into(), request: "shop/login".into(), environment: Some("dev".into()), refresh_minutes: Some(5), ..Default::default() };
    save_panel(&f.ws, &PanelRef::new("shop", "orders").unwrap(), &panel).unwrap();
    save_check(&f.ws, ScheduledCheck { request: "shop/login".into(), folder: false, environment: Some("dev".into()), every_minutes: 5, expect_status: 200 }).unwrap();
    for job in jobs() {
        prepare_approval(&f.ws, &job).unwrap().commit(&f.ws).unwrap();
    }
    f
}

fn jobs() -> [JobId; 2] {
    [JobId::Panel(PanelRef::new("shop", "orders").unwrap()), JobId::Check("shop/login".into())]
}

fn over_mcp(f: &Fixture, delete: Access, yes: bool, tool: &str, args: Value) -> Told {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let confirm = Arc::new(move |question: &ActionQuestion| {
        assert!(question.deletes && question.session_group.is_none_or(|_| !question.action.contains("environment")), "{question:?}");
        seen.lock().unwrap().push(question.summary.clone());
        yes
    });
    let permissions = McpPermissions { read: Access::Allow, write: Access::Allow, send: Access::Allow, delete };
    let server = Server::start_with(f, McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") }, |ctx| ctx);
    let (text, failed) = Agent::connect(&server, json!({"name": "probe"})).call(tool, args);
    let asked = asked.lock().unwrap().clone();
    Told { text, failed, asked }
}

fn environment(name: &str, more: Value) -> Value {
    let mut args = json!({"kind": "environment", "collection": "shop", "name": name});
    args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    args
}

fn names(f: &Fixture) -> Vec<String> {
    f.environments("shop").list().unwrap()
}

fn cookies(f: &Fixture) -> usize {
    CookieJarStore::open(&f.ws, "shop").unwrap().list(Some("dev")).unwrap().len()
}

#[test]
fn an_example_a_panel_and_a_check_go_like_a_request() {
    let f = shop();
    let calls = [
        (json!({"kind": "example", "path": "shop/login", "name": "ok"}), "Deletes: example ok of shop/login"),
        (json!({"kind": "panel", "collection": "shop", "name": "orders"}), "Deletes: panel orders of shop"),
        (json!({"kind": "check", "path": "shop/login"}), "Deletes: the scheduled check of shop/login"),
    ];
    let left = || (list_examples(&f.ws, &path("shop/login")).unwrap().len(), f.ws.root().join("shop/dashboards/orders.panel.json").exists(), list_checks(&f.ws).unwrap().len());
    for (args, shown) in &calls {
        assert!(over_mcp(&f, Access::Deny, true, TOOL, args.clone()).failed);
        let told = over_mcp(&f, Access::Ask, false, TOOL, args.clone());
        assert!(told.asked.len() == 1 && lines(&told.asked[0]).contains(shown), "{}", lines(&told.asked[0]));
        assert_eq!(left(), (1, true, 1));
    }
    for (args, _) in &calls {
        let told = over_mcp(&f, Access::Allow, true, TOOL, args.clone());
        assert!(!told.failed && told.asked.is_empty() && told.text.contains("\"deleted\": true"), "{}", told.text);
        assert!(over_mcp(&f, Access::Allow, true, TOOL, args.clone()).failed, "it is gone");
    }
    assert_eq!(left(), (0, false, 0));
}

#[test]
fn an_environment_is_asked_about_in_every_setting() {
    let f = shop();
    let told = over_mcp(&f, Access::Allow, false, TOOL, environment("dev", json!({"new_default": "test"})));
    assert!(told.failed && told.asked.len() == 1 && names(&f).len() == 3, "{}", told.text);
    let shown = lines(&told.asked[0]);
    for part in ["! Deletes: environment dev of shop with 3 variables", "! Secrets lost: 2: token, session", "! Cookies: 1 cookie deleted", ": sid", "! Used by: 1 panel (orders), 1 scheduled check (shop/login)", "! Approvals: 2 approved schedules", "! Default environment: test instead of dev"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(!shown.contains(TOKEN) && !shown.contains(COOKIE) && !shown.contains("login-value"), "{shown}");
    assert!(over_mcp(&f, Access::Deny, true, TOOL, environment("test", json!({}))).failed && names(&f).len() == 3);
    let told = over_mcp(&f, Access::Allow, true, TOOL, environment("dev", json!({"new_default": "test"})));
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    assert_eq!((names(&f), cookies(&f), CollectionSettings::load_or_create(&f.ws, "shop").unwrap().default_environment.as_deref()), (vec!["live".to_string(), "test".into()], 0, Some("test")));
    assert!(jobs().iter().all(|job| approval_needed(&f.ws, job).is_some()));
}

/// Neither the old values nor the response field that filled a secret can be read once it is gone.
#[test]
fn what_was_hidden_stays_hidden() {
    let f = shop();
    let inline = json!({"collection": "shop", "environment": "test", "request": {"url": "{{base}}/login"}});
    let hidden = |told: Told| !told.failed && !told.text.contains("login-value") && told.text.contains("{{session}}");
    assert!(hidden(over_mcp(&f, Access::Allow, true, "send_request", inline.clone())));
    assert!(!over_mcp(&f, Access::Allow, true, TOOL, environment("dev", json!({"new_default": "test"}))).failed);
    let told = over_mcp(&f, Access::Allow, true, "send_request", inline);
    assert!(hidden(told), "the user made the app hide this field");
    let guess = over_mcp(&f, Access::Allow, true, "create_folder", json!({"path": format!("shop/{TOKEN}")}));
    assert!(guess.failed && !guess.text.contains(TOKEN), "{}", guess.text);
}

#[test]
fn what_the_user_alone_decides_is_refused() {
    let f = shop();
    for (args, reason) in [
        (environment("live", json!({})), "production environment"),
        (environment("dev", json!({})), "\"new_default\" (live, test)"),
        (environment("dev", json!({"new_default": "nothing"})), "environment not found: nothing"),
        (environment("dev", json!({"new_default": "dev"})), "environment not found: dev"),
        (environment("test", json!({"new_default": "live"})), "not the default"),
        (environment("nothing", json!({})), "environment not found"),
        (json!({"kind": "request", "path": "shop/login"}), "delete_item"),
        (json!({"kind": "check", "path": "shop/login", "name": "x"}), "does not belong"),
        (json!({"kind": "example", "path": "shop/login", "name": "../../collection"}), "no example"),
    ] {
        let told = over_mcp(&f, Access::Allow, true, TOOL, args.clone());
        assert!(told.failed && told.text.contains(reason) && told.asked.is_empty(), "{args}: {}", told.text);
    }
    assert_eq!(names(&f).len(), 3);
}

#[test]
fn the_user_can_undo_it_until_the_app_is_closed() {
    let f = shop();
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Ask), ..Default::default() }).unwrap();
    let before = f.environments("shop").load("dev").unwrap();
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    let ctx = ToolContext {
        confirm_delete: Arc::new(move |_| {
            *count.lock().unwrap() += 1;
            true
        }),
        ..f.context(Caller::Chat)
    };
    let journal = SharedJournal::default();
    // In review mode it is asked about and done as well.
    for (turn, review) in [(1, false), (2, true)] {
        let session = ChatWriteSession::new(ctx.clone(), review, journal.clone(), turn);
        session.run("a", TOOL, &json!({"kind": "example", "path": "shop/login", "name": "ok"})).unwrap();
        session.run("b", TOOL, &json!({"kind": "check", "path": "shop/login"})).unwrap();
        let out = session.run("c", TOOL, &environment("dev", json!({"new_default": "test"}))).unwrap();
        assert!(out["deleted"] == true && !out.to_string().contains(TOKEN) && names(&f) == ["live", "test"], "{out}");
        assert_eq!(*asked.lock().unwrap(), 3 * turn as usize, "one question each");
        let report = journal.lock().unwrap().undo_turn(turn, &f.ws);
        assert!(report.skipped.is_empty(), "{report:?}");
        assert!(f.environments("shop").load("dev").unwrap() == before && list_checks(&f.ws).unwrap().len() == 1 && list_examples(&f.ws, &path("shop/login")).unwrap() == ["ok"]);
        assert_eq!(CollectionSettings::load_or_create(&f.ws, "shop").unwrap().default_environment.as_deref(), Some("dev"));
        assert!(approval_needed(&f.ws, &jobs()[1]).is_some(), "the check waits for the user again");
    }
    assert!(load_panel(&f.ws, &PanelRef::new("shop", "orders").unwrap()).is_ok());
}

/// Restoring gives the thing back and not the yes; the user can undo that as well, and both are found in the trash or in
/// their place, never in both.
#[test]
fn what_comes_back_from_the_trash_waits_for_the_user_again() {
    let f = shop();
    let ctx = f.context(Caller::Chat);
    let journal = SharedJournal::default();
    let trash = |session: &ChatWriteSession| session.run("t", "list_trash", &json!({})).unwrap()["items"].as_array().unwrap().len();
    let there = || (list_examples(&f.ws, &path("shop/login")).unwrap().len(), load_panel(&f.ws, &PanelRef::new("shop", "orders").unwrap()).is_ok(), list_checks(&f.ws).unwrap().len());
    let file = f.ws.root().join("shop/dashboards/orders.panel.json");
    let before = std::fs::read(&file).unwrap();
    for (turn, review) in [(1, false), (3, true)] {
        let session = ChatWriteSession::new(ctx.clone(), review, journal.clone(), turn);
        let calls = [json!({"kind": "example", "path": "shop/login", "name": "ok"}), json!({"kind": "panel", "collection": "shop", "name": "orders"}), json!({"kind": "check", "path": "shop/login"})];
        let ids: Vec<Value> = calls.iter().map(|args| session.run("d", TOOL, args).unwrap()["trash_id"].clone()).collect();
        assert_eq!((there(), trash(&session)), ((0, false, 0), 3));
        let later = ChatWriteSession::new(ctx.clone(), review, journal.clone(), turn + 1);
        ids.iter().for_each(|id| assert_eq!(later.run("r", "restore_item", &json!({"trash_id": id})).unwrap()["restored"], true));
        assert_eq!((there(), trash(&later), std::fs::read(&file).unwrap() == before), ((1, true, 1), 0, true));
        assert!(jobs().iter().all(|job| approval_needed(&f.ws, job).is_some()));
        let report = journal.lock().unwrap().undo_turn(turn + 1, &f.ws);
        assert!(report.skipped.is_empty(), "{report:?}");
        assert_eq!((there(), trash(&later)), ((0, false, 0), 3));
        let report = journal.lock().unwrap().undo_turn(turn, &f.ws);
        assert!(report.skipped.is_empty(), "{report:?}");
        assert_eq!((there(), trash(&later)), ((1, true, 1), 0));
    }
}

/// The trash is a folder of the workspace, so somebody else can have written to it.
#[test]
fn a_forged_entry_of_the_trash_writes_nowhere_else() {
    let f = shop();
    let id = |args: Value| serde_json::from_str::<Value>(&over_mcp(&f, Access::Allow, true, TOOL, args).text).unwrap()["trash_id"].as_str().unwrap().to_string();
    let example = id(json!({"kind": "example", "path": "shop/login", "name": "ok"}));
    let check = id(json!({"kind": "check", "path": "shop/login"}));
    let restore = |id: &str| over_mcp(&f, Access::Allow, true, "restore_item", json!({"trash_id": id}));
    let forged = [
        (&example, json!({"kind": "example", "path": "../outside", "name": "ok"})),
        (&example, json!({"kind": "example", "path": "shop/login", "name": "../../../outside"})),
        (&example, json!({"kind": "panel", "collection": "..", "name": "outside"})),
        (&example, json!({"kind": "panel", "collection": "shop", "name": "../../../outside"})),
        (&check, json!({"kind": "check", "path": "shop/other"})),
    ];
    for (id, entry) in forged {
        std::fs::write(f.ws.root().join(format!(".trash/{id}.json")), json!({"entry": entry}).to_string()).unwrap();
        let told = restore(id);
        assert!(told.failed, "{entry}: {}", told.text);
    }
    assert!(!f.dir.join("outside.json").exists() && !f.dir.join("outside.panel.json").exists() && list_checks(&f.ws).unwrap().is_empty());
}

#[test]
fn nothing_is_deleted_under_a_change_that_waits_for_review() {
    let f = shop();
    let ctx = ToolContext { confirm_delete: Arc::new(|_| true), ..f.context(Caller::Chat) };
    let journal = SharedJournal::default();
    let session = ChatWriteSession::new(ctx, true, journal.clone(), 1);
    session.run("1", "set_variables", &json!({"collection": "shop", "environment": "test", "variables": [{"key": "a", "value": "1", "secret": false}]})).unwrap();
    let error = format!("{:#}", session.run("2", TOOL, &environment("test", json!({}))).unwrap_err());
    assert!(error.contains("applied or discarded") && names(&f).len() == 3, "{error}");
    journal.lock().unwrap().discard_all();
    session.run("3", TOOL, &environment("test", json!({}))).unwrap();
    assert_eq!(names(&f), ["dev", "live"]);
}

#[test]
fn the_only_environment_goes_with_its_default() {
    let f = Fixture::new();
    f.shop_dev("https://a.test", 443);
    req_core::default_environment_choice::ensure_default_environment(&f.ws, "shop", None).unwrap();
    let told = over_mcp(&f, Access::Allow, true, TOOL, environment("dev", json!({})));
    assert!(!told.failed && names(&f).is_empty(), "{}", told.text);
    assert_eq!(CollectionSettings::load_or_create(&f.ws, "shop").unwrap().default_environment, None);
}
