//! Dashboard tools through the registry: save, list, read; policies that forbid; no secrets.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::dashboard_panel_store::PanelRef;
use req_core::project_ref::ProjectKey;
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::schedule_approvals::approval_needed;
use req_core::schedule_runner::JobId;
use serde_json::{Value, json};
use std::sync::Arc;

fn ready() -> Fixture {
    let f = Fixture::new();
    let (base, port, _) = echo_server();
    f.shop_dev(&base, port);
    f.ws.write_request(&path("shop/stats"), &RequestDoc { url: "{{base}}/stats".into(), ..Default::default() }).unwrap();
    f
}

fn panel(extra: Value) -> Value {
    let mut args = json!({"collection": "shop", "name": "orders", "request": "shop/stats", "environment": "dev", "refresh_minutes": 5, "extract": {"value": "$.total"}, "chart": "stat"});
    for (key, value) in extra.as_object().unwrap() {
        args[key] = value.clone();
    }
    args
}

#[test]
fn saves_lists_and_reads_a_panel() {
    let f = ready();
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let chat = ToolContext { log: Some(log.clone()), ..f.context(Caller::Chat) };
    let saved = run(&chat, "save_dashboard_panel", panel(json!({"title": "Orders"})));
    assert_eq!(saved["panel"]["title"], "Orders");
    let listed = run(&chat, "list_dashboard_panels", json!({"collection": "Shop"}));
    assert_eq!(listed["panels"][0]["refresh_minutes"], 5);
    log.add_samples(&ProjectKey::of(&f.ws), "shop/orders", &[(1, "".into(), 3.0), (2, "".into(), 4.0)]).unwrap();
    let data = run(&chat, "read_panel_data", json!({"collection": "shop", "name": "orders", "limit": 1}));
    assert_eq!(data["points"], json!([{"at_ms": 2, "x": "", "y": 4.0}]));
    assert!(!format!("{saved}{listed}{data}").contains(TOKEN));
}

#[test]
fn refuses_short_intervals_bad_rules_and_foreign_requests() {
    let f = ready();
    let chat = f.context(Caller::Chat);
    for bad in [
        json!({"refresh_minutes": 0}),
        json!({"refresh_minutes": 0.5}),
        json!({"extract": {}}),
        json!({"extract": {"items": "$.a"}}),
        json!({"request": "shop/nothing"}),
        json!({"request": "other/stats"}),
        json!({"environment": "nope"}),
        json!({"chart": "pie"}),
        json!({"name": "a/b"}),
    ] {
        run_error(&chat, "save_dashboard_panel", panel(bad.clone()));
    }
    assert!(run(&chat, "list_dashboard_panels", json!({}))["panels"].as_array().unwrap().is_empty());
}

#[test]
fn policies_decide_who_may_schedule() {
    let f = ready();
    let set = |policy: CallerPolicy| f.trusted("shop").set_environment_policy("dev", false, policy).unwrap();

    set(CallerPolicy { schedule: Some(Access::Deny), ..Default::default() });
    assert!(run_error(&f.context(Caller::Chat), "save_dashboard_panel", panel(json!({}))).contains("schedules"));

    set(CallerPolicy { mcp: Some(Access::Deny), ..Default::default() });
    assert!(run_error(&f.context(Caller::Mcp), "save_dashboard_panel", panel(json!({}))).contains("mcp"));

    // Saving sends nothing, so it asks nothing: the panel waits for the user's approval instead.
    set(CallerPolicy::default());
    let saved = run(&f.context(Caller::Mcp), "save_dashboard_panel", panel(json!({})));
    assert_eq!(saved["needs_approval"], true);
    assert!(saved["note"].as_str().unwrap().contains("approves"));
    let manual = run(&f.context(Caller::Mcp), "save_dashboard_panel", panel(json!({"name": "manual", "refresh_minutes": null})));
    assert_eq!(manual["needs_approval"], false);

    // Production lets no schedule send unless the user says so; a panel refreshed by hand is fine.
    f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    assert!(run_error(&f.context(Caller::Chat), "save_dashboard_panel", panel(json!({}))).contains("schedules"));
    run(&f.context(Caller::Chat), "save_dashboard_panel", panel(json!({"name": "manual", "refresh_minutes": null})));
}

/// H2d: in review mode a panel is a change like any other.
#[test]
fn a_panel_of_the_chat_is_staged_and_undone_like_other_writes() {
    let f = ready();
    let file = f.ws.root().join("shop/dashboards/orders.panel.json");
    let journal = SharedJournal::default();
    let review = ChatWriteSession::new(f.context(Caller::Chat), true, journal.clone(), 1);
    let staged = review.run("1", "save_dashboard_panel", &panel(json!({}))).unwrap();
    assert!(staged["review"].is_string() && !file.exists());
    let listed = review.run("2", "list_dashboard_panels", &json!({})).unwrap();
    assert_eq!(listed["panels"][0]["name"], "orders");
    let mut waiting = journal.lock().unwrap();
    let id = waiting.find(1, "1").unwrap().id;
    let summary = waiting.entry(id).unwrap().summary.clone();
    assert!(summary.lines.iter().any(|l| l.risk && l.label == "Schedule" && l.text.contains("every 5 min")), "{summary:?}");
    waiting.apply(id, &f.ws).unwrap();
    assert!(file.is_file());
    let job = JobId::Panel(PanelRef::new("shop", "orders").unwrap());
    assert!(approval_needed(&f.ws, &job).is_some(), "applying the file is not approving the schedule");
    assert_eq!(waiting.undo_turn(1, &f.ws).undone, ["1"]);
    assert!(!file.exists());
    drop(waiting);

    // The copy the review runs on knows no policy; the real one decides.
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { chat: Some(Access::Deny), ..Default::default() }).unwrap();
    assert!(review.run("3", "save_dashboard_panel", &panel(json!({}))).is_err());
}
