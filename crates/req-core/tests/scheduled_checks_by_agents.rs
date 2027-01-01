//! `save_scheduled_check` and `list_scheduled_checks`: an agent proposes a check, which sends nothing before the user
//! approved it in the app, and reads what came of it. `list_environments` says where the agent may send. Real MCP
//! server, vault, files, scheduler and log.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, lines, over_mcp};
use common::{Fixture, TOKEN, echo_server, path, run};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::{JobId, RunnerTiming, ScheduleRunner};
use req_core::scheduled_check_store::{ScheduledCheck, find_check, list_checks, save_check};
use req_core::websocket_request::WebSocketDoc;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SAVE: &str = "save_scheduled_check";
const LIST: &str = "list_scheduled_checks";

/// `shop/flow/one` and `shop/flow/missing` (which answers 404) with `dev`, the default.
fn shop() -> (Fixture, common::Seen) {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    req_core::default_environment_choice::ensure_default_environment(&f.ws, "shop", Some("dev")).unwrap();
    for name in ["one", "missing"] {
        let doc = RequestDoc { url: format!("{{{{base}}}}/{name}"), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() };
        f.ws.write_request(&path(&format!("shop/flow/{name}")), &doc).unwrap();
    }
    (f, seen)
}

fn check(request: &str, folder: bool, every_minutes: u32, expect_status: u16) -> ScheduledCheck {
    ScheduledCheck { request: request.into(), folder, environment: Some("dev".into()), every_minutes, expect_status }
}

#[test]
fn a_check_is_written_and_waits_for_the_user() {
    let (f, seen) = shop();
    let told = over_mcp(&f, Access::Ask, || true, SAVE, &json!({"path": "shop/flow/one", "every_minutes": 5}));
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    let shown = lines(&told.asked[0]);
    assert!(shown.contains("New check: shop/flow/one") && shown.contains("! Schedule: sends shop/flow/one every 5 min with environment dev, expects status 200") && shown.contains("Starts: after you approve"), "{shown}");
    let out: Value = serde_json::from_str(&told.text).unwrap();
    assert_eq!((&out["needs_approval"], &out["check"]["environment"]), (&json!(true), &json!("dev")));
    let job = JobId::Check("shop/flow/one".into());
    assert!(approval_needed(&f.ws, &job).is_some() && find_check(&f.ws, &path("shop/flow/one")) == Some(check("shop/flow/one", false, 5, 200)));
    // Approved, then changed by the agent: it waits again. The other one stays.
    prepare_approval(&f.ws, &job).unwrap().commit(&f.ws).unwrap();
    let told = over_mcp(&f, Access::Ask, || true, SAVE, &json!({"path": "shop/flow/one", "every_minutes": 6, "expect_status": 204}));
    assert!(lines(&told.asked[0]).contains("Until now: sends shop/flow/one every 5 min"), "{}", lines(&told.asked[0]));
    assert!(approval_needed(&f.ws, &job).is_some());
    let told = over_mcp(&f, Access::Allow, || true, SAVE, &json!({"path": "shop/flow", "every_minutes": 10080, "environment": "DEV"}));
    assert!(!told.failed && told.asked.is_empty(), "{}", told.text);
    assert_eq!(list_checks(&f.ws).unwrap(), [check("shop/flow/one", false, 6, 204), check("shop/flow", true, 10080, 200)]);
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn what_cannot_run_is_refused() {
    let (f, _) = shop();
    f.ws.write_websocket(&path("shop/live"), &WebSocketDoc { url: "wss://a.test".into(), ..Default::default() }).unwrap();
    std::fs::create_dir_all(f.ws.root().join("shop/empty")).unwrap();
    let refused = |args: Value, reason: &str| {
        let told = over_mcp(&f, Access::Allow, || true, SAVE, &args);
        assert!(told.failed && told.text.contains(reason), "{args}: {}", told.text);
    };
    refused(json!({"path": "shop/nothing", "every_minutes": 5}), "not found");
    refused(json!({"path": "shop/live", "every_minutes": 5}), "WebSocket");
    refused(json!({"path": "shop/empty", "every_minutes": 5}), "no request to run");
    refused(json!({"path": "shop/flow", "every_minutes": 5, "expect_status": 200}), "is a folder");
    refused(json!({"path": "shop/flow/one", "every_minutes": 5, "environment": "nothing"}), "environment not found");
    refused(json!({"path": "shop/flow/one"}), "every_minutes");
    for minutes in [json!(0), json!(10081), json!(1.5), json!("5")] {
        refused(json!({"path": "shop/flow/one", "every_minutes": minutes}), "from 1 to 10080");
    }
    refused(json!({"path": "shop/flow/one", "every_minutes": 5, "expect_status": 99}), "from 100 to 599");
    for policy in [CallerPolicy { schedule: Some(Access::Deny), ..Default::default() }, CallerPolicy { mcp: Some(Access::Deny), ..Default::default() }] {
        f.trusted("shop").set_environment_policy("dev", false, policy).unwrap();
        refused(json!({"path": "shop/flow/one", "every_minutes": 5}), "the policy of environment dev does not let");
    }
    assert!(list_checks(&f.ws).unwrap().is_empty());
}

#[test]
fn the_list_says_what_is_approved_and_what_came_of_it() {
    let (f, seen) = shop();
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let ctx = ToolContext { log: Some(log.clone()), ..f.context(Caller::Mcp) };
    save_check(&f.ws, check("shop/flow/missing", false, 1, 200)).unwrap();
    save_check(&f.ws, check("shop/flow", true, 1, 200)).unwrap();
    save_check(&f.ws, check("shop/flow/one", false, 1, 200)).unwrap();
    for job in ["shop/flow/missing", "shop/flow"] {
        prepare_approval(&f.ws, &JobId::Check(job.into())).unwrap().commit(&f.ws).unwrap();
    }
    let before = run(&ctx, LIST, json!({}));
    assert!(before["checks"].as_array().unwrap().iter().all(|check| check["last_scheduled_result"].is_null()), "{before}");
    let runner = ScheduleRunner::start(log.clone(), RunnerTiming { minute: Duration::from_secs(60), rescan: Duration::from_millis(50) }, Arc::new(|_| {})).unwrap();
    runner.set_workspace(Some(f.ws.clone()));
    let deadline = Instant::now() + Duration::from_secs(20);
    while seen.lock().unwrap().len() < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(runner);
    let listed = run(&ctx, LIST, json!({"collection": "SHOP"}));
    let of = |path: &str| listed["checks"].as_array().unwrap().iter().find(|check| check["path"] == path).unwrap().clone();
    let (missing, folder, one) = (of("shop/flow/missing"), of("shop/flow"), of("shop/flow/one"));
    assert_eq!((&missing["state"], &missing["last_scheduled_result"]["status"], &missing["last_scheduled_result"]["passed"]), (&json!("approved"), &json!(404), &json!(false)), "{listed}");
    assert_eq!((&folder["last_scheduled_result"]["requests"], &folder["expect_status"]), (&json!(2), &Value::Null), "{listed}");
    assert_eq!((&one["state"], one["waits_because"].as_str().unwrap().contains("not approved yet")), (&json!("waiting_for_approval"), true));
    assert!(!listed.to_string().contains(TOKEN) && run(&ctx, LIST, json!({"collection": "other"}))["checks"] == json!([]));
}

#[test]
fn the_chat_reviews_and_undoes_a_check() {
    let (f, _) = shop();
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    session.run("0", "save_request", &json!({"path": "shop/fresh", "request": {"url": "{{base}}/fresh"}})).unwrap();
    let staged = session.run("1", SAVE, &json!({"path": "shop/fresh", "every_minutes": 5})).unwrap();
    assert!(staged["needs_approval"] == true && staged["review"].is_string(), "{staged}");
    let listed = session.run("2", LIST, &json!({})).unwrap();
    assert!(listed["checks"][0]["waits_because"].as_str().unwrap().contains("review"), "{listed}");
    assert!(list_checks(&f.ws).unwrap().is_empty());
    let (_, errors) = journal.lock().unwrap().apply_all(&f.ws);
    assert!(errors.is_empty() && list_checks(&f.ws).unwrap().len() == 1, "{errors:?}");
    assert!(approval_needed(&f.ws, &JobId::Check("shop/fresh".into())).is_some(), "applying is no approval");

    let journal = SharedJournal::default();
    ChatWriteSession::new(f.context(Caller::Chat), false, journal.clone(), 1).run("1", SAVE, &json!({"path": "shop/flow", "every_minutes": 5})).unwrap();
    assert_eq!(list_checks(&f.ws).unwrap().len(), 2);
    journal.lock().unwrap().undo_turn(1, &f.ws);
    assert_eq!(list_checks(&f.ws).unwrap().len(), 1);
}

#[test]
fn an_agent_learns_where_it_may_send_and_no_more() {
    let (f, _) = shop();
    let mut trusted = f.trusted("shop");
    f.environments("shop").set_variable("live", "a", "1", Some(false)).unwrap();
    trusted.set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Ask), chat: Some(Access::Deny), ..Default::default() }).unwrap();
    trusted.set_environment_policy("live", true, CallerPolicy::default()).unwrap();
    trusted.set_allowed_hosts(vec!["*.shop.test".into()]).unwrap();
    let list = |caller| run(&f.context(caller), "list_environments", json!({"collection": "shop"}));
    assert_eq!((&list(Caller::Mcp)["may_send"]["dev"], &list(Caller::Chat)["may_send"]["dev"]), (&json!("ask"), &json!("deny")));
    assert_eq!(list(Caller::Mcp)["may_send"]["live"], json!(CallerPolicy::default().access(Caller::Mcp, true)));
    assert_eq!((&list(Caller::Mcp)["allowed_hosts"], &list(Caller::Mcp)["environments"]), (&json!(["*.shop.test"]), &json!(["dev", "live"])));
}
