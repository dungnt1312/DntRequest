//! Where the tools for folders, examples, panels and search meet those for environments, checks and deleting: what waits
//! for review beside a renamed environment, panels that follow it, the trash, and secrets that search must not tell.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::over_mcp;
use common::{Fixture, TOKEN, path, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::capture_approvals::rename_environment_of_user;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::collection_settings::CollectionSettings;
use req_core::dashboard_panel_store::{PanelRef, load_panel};
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_colors::FolderColors;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::response_examples_store::list_examples;
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::JobId;
use req_core::scheduled_check_store::find_check;
use req_core::value_panel_approvals::{confirm_shown_value_panel, panel_waits, waiting_value_panel};
use serde_json::{Value, json};
use std::sync::Arc;

struct Shop {
    f: Fixture,
    log: Arc<RequestLog>,
}

impl Shop {
    /// `dev` (the default) and `test`; the requests `shop/a/one`, `shop/a/two` with an example, and a panel by hand of `dev`.
    fn new() -> Self {
        let f = Fixture::new();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let _ = request.respond(tiny_http::Response::from_string(r#"{"total": 7}"#));
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        f.shop_dev(&base, port);
        let policy = CallerPolicy { mcp: Some(Access::Allow), schedule: Some(Access::Allow), ..Default::default() };
        f.trusted("shop").set_environment_policy("dev", false, policy).unwrap();
        f.environments("shop").save(&Environment { name: "test".into(), variables: vec![EnvVar { secret: false, ..EnvVar::new("base", &base) }], ..Default::default() }).unwrap();
        CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = Some("dev".into())).unwrap();
        for name in ["one", "two"] {
            f.ws.write_request(&path(&format!("shop/a/{name}")), &RequestDoc { url: format!("{{{{base}}}}/{name}"), ..Default::default() }).unwrap();
        }
        let log = Arc::new(RequestLog::open(&f.dir.join("requests.sqlite")).unwrap());
        let shop = Self { f, log };
        run(&shop.agent(), "save_response_example", json!({"path": "shop/a/two", "label": "ok", "status": 200}));
        run(&shop.agent(), "save_dashboard_panel", panel("by hand", Some("dev"), None));
        shop
    }

    fn agent(&self) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), ..self.f.context(Caller::Mcp) }
    }

    /// A turn of the chat; the user says yes to what is asked at once.
    fn chat(&self, review: bool, journal: &SharedJournal) -> ChatWriteSession {
        ChatWriteSession::new(ToolContext { log: Some(self.log.clone()), ..self.f.context(Caller::Chat) }, review, journal.clone(), 1)
    }

    fn rename_environment(&self, from: &str, to: &str) {
        let told = over_mcp(&self.f, Access::Allow, || true, "save_environment", &json!({"collection": "shop", "name": from, "rename_to": to}));
        assert!(!told.failed, "{}", told.text);
    }

    fn approve(&self, job: &JobId) {
        prepare_approval(&self.f.ws, job).unwrap().commit(&self.f.ws).unwrap();
    }

    fn environment_of(&self, name: &str) -> Option<String> {
        load_panel(&self.f.ws, &id(name)).unwrap().environment
    }
}

fn id(name: &str) -> PanelRef {
    PanelRef::new("shop", name).unwrap()
}

fn panel(name: &str, environment: Option<&str>, minutes: Option<u32>) -> Value {
    json!({"collection": "shop", "name": name, "request": "shop/a/one", "environment": environment, "refresh_minutes": minutes, "extract": {"value": "$.total"}})
}

fn rename_panel(from: &str, to: &str) -> Value {
    json!({"collection": "shop", "name": to, "rename_from": from})
}

fn refresh(name: &str) -> Value {
    json!({"collection": "shop", "name": name})
}

/// Everything else may be proposed: it does not depend on which name the environment has in the end.
#[test]
fn beside_a_renamed_environment_only_what_names_one_is_refused() {
    let shop = Shop::new();
    let ws = &shop.f.ws;
    run(&shop.agent(), "save_dashboard_panel", panel("plain", None, None));
    let journal = SharedJournal::default();
    let session = shop.chat(true, &journal);
    session.run("0", "save_environment", &json!({"collection": "shop", "name": "dev", "rename_to": "staging"})).unwrap();
    let possible = [
        ("order_items", json!({"parent": "shop/a", "names": ["two", "one"]})),
        ("save_folder_settings", json!({"path": "shop/a", "settings": {"color": "Red"}})),
        ("save_requests", json!({"requests": [{"path": "shop/b/new", "request": {"url": "{{base}}/new"}}], "folders": [{"path": "shop/b", "color": "Blue"}]})),
        ("save_request", json!({"path": "shop/a/copy", "copy_from": "shop/a/one"})),
        ("save_response_example", json!({"path": "shop/a/two", "label": "fine", "rename_from": "ok"})),
        ("save_dashboard_panel", rename_panel("plain", "plainer")),
    ];
    for (tool, args) in &possible {
        session.run("1", tool, args).unwrap_or_else(|error| panic!("{tool}: {error:#}"));
    }
    let refused = [
        ("save_dashboard_panel", rename_panel("by hand", "hand")),
        ("save_dashboard_panel", panel("other", Some("dev"), None)),
        ("save_scheduled_check", json!({"path": "shop/a/one", "every_minutes": 5})),
        ("save_environment", json!({"collection": "shop", "name": "fresh"})),
        ("delete_entry", json!({"kind": "environment", "collection": "shop", "name": "test"})),
    ];
    for (tool, args) in &refused {
        let error = format!("{:#}", session.run("2", tool, args).expect_err(tool));
        assert!(error.contains("applied or discarded"), "{tool}: {error}");
    }
    let (applied, errors) = journal.lock().unwrap().apply_all(ws);
    assert!(errors.is_empty() && applied.len() == possible.len() + 1, "{errors:?}");
    assert_eq!((shop.environment_of("by hand").as_deref(), shop.environment_of("plainer")), (Some("staging"), None));
    let colors = FolderColors::load(ws);
    assert_eq!((colors.of(&path("shop/a")), colors.of(&path("shop/b"))), (Some("Red"), Some("Blue")));
    assert!(ws.exists(&path("shop/b/new")) && ws.exists(&path("shop/a/copy")) && list_examples(ws, &path("shop/a/two")).unwrap() == ["fine"]);

    let report = journal.lock().unwrap().undo_turn(1, ws);
    assert!(report.skipped.is_empty(), "{report:?}");
    assert_eq!((shop.environment_of("by hand").as_deref(), FolderColors::load(ws).of(&path("shop/a"))), (Some("dev"), None));
    assert!(load_panel(ws, &id("plain")).is_ok() && list_examples(ws, &path("shop/a/two")).unwrap() == ["ok"]);
}

/// A colour or an order of the collection is no reason to keep what belongs to it; the change of the entry itself is.
#[test]
fn an_entry_goes_beside_a_colour_and_an_order_that_wait() {
    let shop = Shop::new();
    let journal = SharedJournal::default();
    let session = shop.chat(true, &journal);
    session.run("1", "save_requests", &json!({"requests": [{"path": "shop/a/three", "request": {"url": "{{base}}/three"}}], "folders": [{"path": "shop", "color": "Green"}]})).unwrap();
    session.run("2", "order_items", &json!({"names": ["shop"]})).unwrap();
    session.run("3", "save_environment", &json!({"collection": "shop", "name": "fresh"})).unwrap();
    for args in [json!({"kind": "example", "path": "shop/a/two", "name": "ok"}), json!({"kind": "environment", "collection": "shop", "name": "test"})] {
        let out = session.run("4", "delete_entry", &args).unwrap_or_else(|error| panic!("{args}: {error:#}"));
        assert_eq!(out["deleted"], true);
    }
    // The next call works on a new review copy, with all that waits.
    let listed = session.run("5", "list_items", &json!({})).unwrap();
    assert!(listed["items"][0]["color"] == "Green" && listed.to_string().contains("shop/a/three"), "{listed}");
    session.run("6", "save_dashboard_panel", &rename_panel("by hand", "hand")).unwrap();
    let error = format!("{:#}", session.run("7", "delete_entry", &json!({"kind": "panel", "collection": "shop", "name": "by hand"})).unwrap_err());
    assert!(error.contains("applied or discarded"), "{error}");
    let (_, errors) = journal.lock().unwrap().apply_all(&shop.f.ws);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(shop.f.environments("shop").list().unwrap(), ["dev", "fresh"]);
    assert_eq!((FolderColors::load(&shop.f.ws).of(&path("shop")), shop.environment_of("hand").as_deref()), (Some("Green"), Some("dev")));
}

#[test]
fn a_panel_is_refreshed_with_the_new_name_of_its_environment() {
    let shop = Shop::new();
    let agent = shop.agent();
    run(&agent, "save_dashboard_panel", panel("timed", Some("dev"), Some(5)));
    shop.approve(&JobId::Panel(id("timed")));
    shop.rename_environment("dev", "staging");
    assert_eq!(run(&agent, "refresh_panel", refresh("by hand"))["points"][0]["y"], 7.0);
    // The yes named the old environment, so one that sends by itself waits again, for a refresh too.
    assert!(run_error(&agent, "refresh_panel", refresh("timed")).contains("Nothing was sent"));
    shop.approve(&JobId::Panel(id("timed")));
    assert_eq!(run(&agent, "refresh_panel", refresh("timed"))["refreshed"], true);

    // Under its own new name it keeps that yes, and follows the environment again.
    run(&agent, "save_dashboard_panel", rename_panel("timed", "orders"));
    assert_eq!(run(&agent, "refresh_panel", refresh("orders"))["refreshed"], true);
    shop.rename_environment("staging", "dev");
    assert_eq!((shop.environment_of("orders").as_deref(), shop.environment_of("by hand").as_deref()), (Some("dev"), Some("dev")));
    assert!(approval_needed(&shop.f.ws, &JobId::Panel(id("orders"))).is_some());
    assert_eq!(run(&agent, "refresh_panel", refresh("by hand"))["refreshed"], true);
}

#[test]
fn a_renamed_panel_leaves_the_checks_and_the_users_yes_alone() {
    let shop = Shop::new();
    let (ws, agent) = (&shop.f.ws, shop.agent());
    run(&agent, "save_scheduled_check", json!({"path": "shop/a/one", "every_minutes": 5, "environment": "dev"}));
    let check = JobId::Check("shop/a/one".into());
    shop.approve(&check);
    let before = find_check(ws, &path("shop/a/one")).unwrap();
    run(&agent, "save_dashboard_panel", json!({"collection": "shop", "name": "total", "request": "shop/a/one", "environment": "dev", "response_value": {"path": "$.total"}}));
    confirm_shown_value_panel(ws, &waiting_value_panel(ws, &id("total")).unwrap().unwrap()).unwrap();

    run(&agent, "save_dashboard_panel", rename_panel("total", "sum"));
    assert_eq!((find_check(ws, &path("shop/a/one")), approval_needed(ws, &check)), (Some(before), None));
    // The user's own rename of the environment keeps the yes to a value panel, also under the name an agent gave it.
    rename_environment_of_user(ws, "shop", "dev", "staging").unwrap();
    assert!(!panel_waits(ws, &id("sum"), &load_panel(ws, &id("sum")).unwrap()).unwrap());
    assert_eq!(find_check(ws, &path("shop/a/one")).unwrap().environment.as_deref(), Some("staging"));
    assert_eq!(run(&agent, "refresh_panel", refresh("sum"))["refreshed"], true);
}

/// What `delete_entry` says about the trash is what `list_trash` has: all but an environment.
#[test]
fn the_trash_has_all_but_environments() {
    let shop = Shop::new();
    let agent = shop.agent();
    run(&agent, "save_scheduled_check", json!({"path": "shop/a/one", "every_minutes": 5, "environment": "dev"}));
    let mut ids = Vec::new();
    for args in [json!({"kind": "example", "path": "shop/a/two", "name": "ok"}), json!({"kind": "panel", "collection": "shop", "name": "by hand"}), json!({"kind": "check", "path": "shop/a/one"})] {
        let out = run(&agent, "delete_entry", args);
        assert!(out["deleted"] == true && out["note"].as_str().unwrap().contains("Moved to the trash"), "{out}");
        ids.push(out["trash_id"].clone());
    }
    let out = run(&agent, "delete_entry", json!({"kind": "environment", "collection": "shop", "name": "test"}));
    assert!(out["note"].as_str().unwrap().contains("no trash") && out.get("trash_id").is_none(), "{out}");
    let listed = run(&agent, "list_trash", json!({}))["items"].as_array().unwrap().clone();
    let mut kinds: Vec<_> = listed.iter().map(|row| (row["kind"].as_str().unwrap(), row["path"].as_str().unwrap())).collect();
    kinds.sort();
    assert_eq!(kinds, [("check", "shop/a/one"), ("example", "shop/a/two"), ("panel", "shop")]);
    for id in ids {
        assert_eq!(run(&agent, "restore_item", json!({"trash_id": id}))["restored"], true);
        run_error(&agent, "restore_item", json!({"trash_id": id}));
    }
    assert!(list_examples(&shop.f.ws, &path("shop/a/two")).unwrap() == ["ok"] && load_panel(&shop.f.ws, &id("by hand")).is_ok() && find_check(&shop.f.ws, &path("shop/a/one")).is_some());
    assert_eq!(run(&agent, "list_trash", json!({})), json!({"items": []}));
    run(&agent, "delete_entry", json!({"kind": "example", "path": "shop/a/two", "name": "ok"}));
    // A request goes there with its examples, and comes back with them.
    run(&agent, "save_response_example", json!({"path": "shop/a/two", "label": "kept", "status": 200}));
    run(&agent, "delete_item", json!({"path": "shop/a/two"}));
    let listed = run(&agent, "list_trash", json!({}));
    let rows = listed["items"].as_array().unwrap();
    let request = rows.iter().find(|row| row["kind"] == "request").unwrap();
    assert_eq!((rows.len(), &request["path"]), (2, &json!("shop/a/two")));
    // Its example has no place before the request is back.
    let example = rows.iter().find(|row| row["kind"] == "example").unwrap();
    assert!(run_error(&agent, "restore_item", json!({"trash_id": example["trash_id"]})).contains("restore the request first"));
    run(&agent, "restore_item", json!({"trash_id": request["trash_id"]}));
    assert_eq!(list_examples(&shop.f.ws, &path("shop/a/two")).unwrap(), ["kept"]);
    run(&agent, "restore_item", json!({"trash_id": example["trash_id"]}));
    assert_eq!((list_examples(&shop.f.ws, &path("shop/a/two")).unwrap().len(), run(&agent, "list_trash", json!({}))), (2, json!({"items": []})));
}

#[test]
fn search_tells_no_secret_of_an_environment_an_agent_made_renamed_or_deleted() {
    const NEW: &str = "zq81-made-by-agent-77";
    let shop = Shop::new();
    let set = |tool: &str, args: Value| {
        let told = over_mcp(&shop.f, Access::Allow, || true, tool, &args);
        assert!(!told.failed, "{}", told.text);
    };
    set("save_environment", json!({"collection": "shop", "name": "made"}));
    set("set_variables", json!({"collection": "shop", "environment": "made", "variables": [{"key": "made_key", "value": NEW}]}));
    shop.rename_environment("dev", "staging");
    // Pasted into a file by hand.
    let pasted = RequestDoc { url: "http://a.test".into(), headers: vec![KeyValue::new("X-New", NEW), KeyValue::new("X-Old", TOKEN)], ..Default::default() };
    shop.f.ws.write_request(&path("shop/pasted"), &pasted).unwrap();
    let journal = SharedJournal::default();
    let hits = |review: bool, text: &str| {
        let session = shop.chat(review, &journal);
        session.run("1", "search_requests", &json!({"text": text})).unwrap()
    };
    let nothing = |state: &str| {
        for piece in [&NEW[..6], &NEW[5..12], &NEW[14..], &TOKEN[..6], &TOKEN[6..]] {
            for review in [false, true] {
                assert_eq!(hits(review, piece)["hits"], json!([]), "{state}: {piece}");
            }
        }
        let shown = hits(true, "X-").to_string();
        assert!(shown.contains("{{made_key}}") && shown.contains("{{token}}"), "{state}: {shown}");
    };
    nothing("made and renamed");
    shop.rename_environment("made", "made again");
    // Something waits, so in review mode the search runs on the copy, which has no vault.
    shop.chat(true, &journal).run("0", "save_request", &json!({"path": "shop/waits", "request": {"url": "http://a.test/w"}})).unwrap();
    nothing("renamed twice");
    run(&shop.agent(), "delete_entry", json!({"kind": "environment", "collection": "shop", "name": "made again"}));
    nothing("deleted");
}
