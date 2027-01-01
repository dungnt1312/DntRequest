//! Panels in the hands of agents: another name keeps the user's yes, anything else does not; the list tells what waits; and
//! a refresh is an ordinary send of the agent.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{lines, over_mcp};
use common::{Fixture, echo_server, path, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::dashboard_panel_store::{PanelRef, load_panel};
use req_core::project_ref::ProjectKey;
use req_core::request_log_store::RequestLog;
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::JobId;
use req_core::value_panel_approvals::{confirm_shown_value_panel, panel_waits, waiting_value_panel};
use serde_json::{Value, json};
use std::sync::Arc;

struct Shop {
    f: Fixture,
    log: Arc<RequestLog>,
    seen: common::Seen,
}

fn numbers() -> (String, u16, common::Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = common::Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            log.lock().unwrap().push(request.url().to_string());
            let _ = request.respond(tiny_http::Response::from_string(r#"{"total": 7}"#));
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

impl Shop {
    fn new() -> Self {
        let f = Fixture::new();
        let (base, port, seen) = numbers();
        f.shop_dev(&base, port);
        let everybody = CallerPolicy { mcp: Some(Access::Allow), schedule: Some(Access::Allow), ..Default::default() };
        f.trusted("shop").set_environment_policy("dev", false, everybody).unwrap();
        let log = Arc::new(RequestLog::open(&f.dir.join("requests.sqlite")).unwrap());
        let shop = Self { f, log, seen };
        run(&shop.ctx(), "save_request", json!({"path": "shop/stats", "request": {"url": "{{base}}/stats"}}));
        shop
    }

    fn ctx(&self) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), ..self.f.context(Caller::Mcp) }
    }

    fn listed(&self, name: &str) -> Value {
        let all = run(&self.ctx(), "list_dashboard_panels", json!({"collection": "shop"}));
        all["panels"].as_array().unwrap().iter().find(|panel| panel["name"] == name).cloned().unwrap_or_default()
    }

    fn sends(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

fn id(name: &str) -> PanelRef {
    PanelRef::new("shop", name).unwrap()
}

fn timed(name: &str) -> Value {
    json!({"collection": "shop", "name": name, "title": "Orders", "request": "shop/stats", "environment": "dev", "refresh_minutes": 5, "extract": {"value": "$.total"}, "chart": "stat"})
}

fn value(name: &str) -> Value {
    json!({"collection": "shop", "name": name, "title": "Total", "request": "shop/stats", "environment": "dev", "response_value": {"path": "$.total"}})
}

fn rename(from: &str, to: &str) -> Value {
    json!({"collection": "shop", "name": to, "rename_from": from})
}

fn refresh(name: &str) -> Value {
    json!({"collection": "shop", "name": name})
}

fn approve(shop: &Shop, name: &str) {
    prepare_approval(&shop.f.ws, &JobId::Panel(id(name))).unwrap().commit(&shop.f.ws).unwrap();
}

fn confirm(shop: &Shop, name: &str) {
    let shown = waiting_value_panel(&shop.f.ws, &id(name)).unwrap().unwrap();
    confirm_shown_value_panel(&shop.f.ws, &shown).unwrap();
}

#[test]
fn the_list_tells_what_waits_for_the_user() {
    let shop = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_dashboard_panel", timed("timed"));
    run(&ctx, "save_dashboard_panel", value("value"));
    let mut by_hand = timed("by hand");
    by_hand.as_object_mut().unwrap().remove("refresh_minutes");
    run(&ctx, "save_dashboard_panel", by_hand);
    assert_eq!((&shop.listed("timed")["needs_approval"], &shop.listed("value")["needs_confirmation"]), (&json!(true), &json!(true)));
    assert_eq!(shop.listed("by hand")["needs_approval"], false);
    approve(&shop, "timed");
    confirm(&shop, "value");
    assert_eq!((&shop.listed("timed")["needs_approval"], &shop.listed("value")["needs_confirmation"]), (&json!(false), &json!(false)));

    // The review copy of the chat knows no approval: they are read where they are.
    let journal = SharedJournal::default();
    let session = ChatWriteSession::new(ToolContext { caller: Caller::Chat, ..shop.ctx() }, true, journal, 1);
    session.run("1", "create_folder", &json!({"path": "shop/new"})).unwrap();
    let staged = |session: &ChatWriteSession, name: &str| session.run("2", "list_dashboard_panels", &json!({})).unwrap()["panels"].as_array().unwrap().iter().find(|panel| panel["name"] == name).cloned().unwrap();
    assert_eq!((&staged(&session, "timed")["needs_approval"], &staged(&session, "value")["needs_confirmation"]), (&json!(false), &json!(false)));
    let mut faster = timed("timed");
    faster["refresh_minutes"] = json!(1);
    session.run("3", "save_dashboard_panel", &faster).unwrap();
    assert_eq!(staged(&session, "timed")["needs_approval"], true, "what is proposed is not what was approved");
}

#[test]
fn a_pure_rename_keeps_the_yes_and_the_points() {
    let shop = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_dashboard_panel", timed("timed"));
    run(&ctx, "save_dashboard_panel", value("value"));
    approve(&shop, "timed");
    confirm(&shop, "value");
    shop.log.add_samples(&ProjectKey::of(&shop.f.ws), &id("timed").key(), &[(5, String::new(), 1.)]).unwrap();

    let told = over_mcp(&shop.f, Access::Ask, || true, "save_dashboard_panel", &rename("value", "sum"));
    assert!(!told.failed, "{}", told.text);
    assert_eq!(lines(&told.asked[0]), "Renames panel: value of shop → sum\n");
    assert!(!panel_waits(&shop.f.ws, &id("sum"), &load_panel(&shop.f.ws, &id("sum")).unwrap()).unwrap());

    let saved = run(&ctx, "save_dashboard_panel", rename("timed", "orders"));
    assert_eq!((&saved["needs_approval"], &saved["renamed_from"], &saved["panel"]["title"]), (&json!(false), &json!("timed"), &json!("Orders")));
    assert_eq!(approval_needed(&shop.f.ws, &JobId::Panel(id("orders"))), None);
    assert!(load_panel(&shop.f.ws, &id("timed")).is_err());
    assert_eq!(run(&ctx, "read_panel_data", refresh("orders"))["points"].as_array().unwrap().len(), 1, "its points come along");
}

#[test]
fn a_rename_with_another_change_waits_again() {
    let shop = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_dashboard_panel", timed("timed"));
    approve(&shop, "timed");
    let mut args = timed("orders");
    args["rename_from"] = json!("timed");
    args["refresh_minutes"] = json!(1);
    assert_eq!(run(&ctx, "save_dashboard_panel", args)["needs_approval"], true);
    assert!(approval_needed(&shop.f.ws, &JobId::Panel(id("orders"))).is_some() && load_panel(&shop.f.ws, &id("timed")).is_err());

    run(&ctx, "save_dashboard_panel", timed("other"));
    assert!(run_error(&ctx, "save_dashboard_panel", rename("orders", "other")).contains("already"));
    assert!(run_error(&ctx, "save_dashboard_panel", rename("lost", "new")).contains("lost"));
    // A new panel under the old name has no yes.
    run(&ctx, "save_dashboard_panel", timed("timed"));
    assert!(approval_needed(&shop.f.ws, &JobId::Panel(id("timed"))).is_some());
}

#[test]
fn a_rename_is_staged_applied_and_taken_back_with_its_yes() {
    let shop = Shop::new();
    let ws = &shop.f.ws;
    run(&shop.ctx(), "save_dashboard_panel", timed("timed"));
    approve(&shop, "timed");
    let journal = SharedJournal::default();
    let session = ChatWriteSession::new(ToolContext { caller: Caller::Chat, ..shop.ctx() }, true, journal.clone(), 1);
    let staged = session.run("1", "save_dashboard_panel", &rename("timed", "orders")).unwrap();
    assert_eq!(staged["needs_approval"], false);
    assert!(load_panel(ws, &id("timed")).is_ok(), "only proposed");
    let (_, errors) = journal.lock().unwrap().apply_all(ws);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(approval_needed(ws, &JobId::Panel(id("orders"))), None);
    assert!(journal.lock().unwrap().undo_turn(1, ws).skipped.is_empty());
    assert_eq!(approval_needed(ws, &JobId::Panel(id("timed"))), None);
}

#[test]
fn a_panel_that_waits_is_not_refreshed() {
    let shop = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_dashboard_panel", timed("timed"));
    run(&ctx, "save_dashboard_panel", value("value"));
    for name in ["timed", "value"] {
        let error = run_error(&ctx, "refresh_panel", refresh(name));
        assert!(error.contains("user") && error.contains("Nothing was sent"), "{error}");
    }
    assert!(run_error(&ctx, "refresh_panel", refresh("lost")).contains("lost"));
    assert_eq!(shop.sends(), 0);
}

#[test]
fn a_refresh_is_a_send_of_the_agent_and_stores_the_points() {
    let shop = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_dashboard_panel", timed("timed"));
    approve(&shop, "timed");
    let done = run(&ctx, "refresh_panel", refresh("timed"));
    assert_eq!((&done["refreshed"], &done["status"], &done["points"][0]["y"]), (&json!(true), &json!(200), &json!(7.0)));
    assert_eq!(run(&ctx, "read_panel_data", refresh("timed"))["points"].as_array().unwrap().len(), 1);
    let rows = shop.log.query(&Default::default(), 10, 0).unwrap();
    assert_eq!((rows.len(), rows[0].caller.as_str()), (1, "mcp"), "not as the user, nor as the schedule");

    run(&ctx, "save_dashboard_panel", value("value"));
    confirm(&shop, "value");
    assert_eq!(run(&ctx, "refresh_panel", refresh("value"))["refreshed"], true);
    let data = run(&ctx, "read_panel_data", refresh("value"));
    assert_eq!((&data["responses"], &data["points"].as_array().unwrap().last().unwrap()["y"]), (&json!(2), &json!(7.0)), "of both sends of the request");
}

#[test]
fn the_policy_for_agents_counts_and_not_the_one_for_schedules() {
    let shop = Shop::new();
    let ctx = shop.ctx();
    run(&ctx, "save_dashboard_panel", timed("timed"));
    let policy = |mcp| CallerPolicy { mcp: Some(mcp), schedule: Some(Access::Allow), ..Default::default() };
    shop.f.trusted("shop").set_environment_policy("dev", false, policy(Access::Deny)).unwrap();
    approve(&shop, "timed");
    assert!(run_error(&ctx, "refresh_panel", refresh("timed")).contains("Nothing was sent"));
    // Asked, and the user says no (`Fixture::context`).
    shop.f.trusted("shop").set_environment_policy("dev", false, policy(Access::Ask)).unwrap();
    assert!(run_error(&ctx, "refresh_panel", refresh("timed")).contains("Nothing was sent"));
    assert_eq!(shop.sends(), 0);
}

#[test]
fn an_answer_without_the_number_is_told() {
    let shop = Shop::new();
    let (base, port, _) = echo_server();
    shop.f.also_allow(port);
    let ctx = shop.ctx();
    run(&ctx, "save_request", json!({"path": "shop/text", "request": {"url": format!("{base}/x")}}));
    let mut args = timed("text");
    (args["request"], args["refresh_minutes"]) = (json!("shop/text"), Value::Null);
    run(&ctx, "save_dashboard_panel", args);
    let error = run_error(&ctx, "refresh_panel", refresh("text"));
    assert!(error.contains("was sent") && error.contains("JSON"), "{error}");
    assert!(shop.f.ws.exists(&path("shop/text")));
}
