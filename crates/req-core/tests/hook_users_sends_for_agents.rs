//! What an agent reads of sends and runs of the user, whose hooks may have compared something the agent wrote with a
//! secret (R6-6, R6-7), and of scripts another program brought (R6-12).

mod common;
mod hook_common;

use common::{Fixture, path, run};
use hook_common::{REQUEST, Shop, request, shop, with_header};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::collection_runner::{RunOptions, plan_run, run_collection};
use req_core::folder_settings::FolderSettings;
use req_core::request_hooks::{Hooks, ImportedScripts};
use req_core::request_model::RequestDoc;
use req_core::run_report::save_report;
use serde_json::{Value, json};

const RIGHT: &str = "tok-9";
const WRONG: &str = "tok-8";
const COMPARES: &str = "vars.get('token').startsWith(request.headers.get('X-G'))";

fn agent(shop: &Shop) -> ToolContext {
    ToolContext { log: Some(shop.log.clone()), ..shop.f.context(Caller::Mcp) }
}

/// The user sends what an agent wrote; then the agent asks everything the log tells.
fn told_of_a_send(script: &str, guess: &str) -> Vec<Value> {
    let shop = shop();
    shop.f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{}", shop.port), format!("localhost:{}", shop.port)]).unwrap();
    shop.write(&with_header(request(script, ""), "X-G", guess));
    shop.approve();
    shop.send();
    let ctx = agent(&shop);
    let ask = |tool: &str, args: Value| run(&ctx, tool, args);
    let row = ask("query_request_log", json!({}))["rows"][0].clone();
    assert_eq!(row["item_path"], REQUEST);
    let count = |args: Value| json!(ask("query_request_log", args)["rows"].as_array().unwrap().len());
    let stats = ask("request_stats", json!({}));
    let slowest = json!([stats["slowest"][0]["method"], stats["slowest"][0]["url_or_path"], stats["slowest"].as_array().unwrap().len()]);
    vec![row["method"].clone(), row["host"].clone(), row["url"].clone(), count(json!({"method": "PUT"})), count(json!({"method": "GET"})), count(json!({"text": "localhost"})), slowest]
}

#[test]
fn the_log_does_not_tell_what_a_hook_made_of_the_users_request() {
    for change in ["request.method = 'PUT'", "request.url = request.url.replace('127.0.0.1', 'localhost')"] {
        let script = format!("if ({COMPARES}) {change}");
        assert_eq!(told_of_a_send(&script, RIGHT), told_of_a_send(&script, WRONG), "{change}");
    }
}

#[test]
fn a_failing_request_is_grouped_without_its_method() {
    let told = |guess: &str| {
        let shop = hook_common::shop_on(hook_common::answering(|_| (500, "no".into())));
        shop.write(&with_header(request(&format!("if ({COMPARES}) request.method = 'PUT'"), ""), "X-G", guess));
        shop.approve();
        shop.send();
        run(&agent(&shop), "request_stats", json!({}))["top_failing"].clone()
    };
    let (right, wrong) = (told(RIGHT), told(WRONG));
    assert!(right == wrong && right[0]["failures"] == 1, "{right} {wrong}");
}

/// The report of a run of the user, as the agent reads it later.
#[test]
fn a_report_does_not_tell_that_a_hook_ended_the_run() {
    let shop = shop();
    shop.write_at("shop/auth/z-last", &RequestDoc { url: "{{base}}/last".into(), ..Default::default() });
    shop.write(&with_header(request("", &format!("if ({COMPARES}) throw new Error('yes')")), "X-G", RIGHT));
    shop.approve();
    let target = path("shop/auth");
    let options = RunOptions { environment: Some("dev".into()), stop_on_failure: true, ..Default::default() };
    let report = run_collection(&shop.ctx, &target, &plan_run(&shop.f.ws, &target).unwrap(), &options, Caller::User, |_| {}).unwrap();
    assert!(report.stopped.as_ref().is_some_and(|text| text.contains("failed")) && report.results.len() == 1);
    save_report(&shop.f.ws, &report).unwrap();
    let read = run(&agent(&shop), "read_run_report", json!({"id": report.id}));
    assert_eq!((&read["stopped"], &read["results"][0]["outcome"]), (&json!("ended early"), &json!("passed")), "{read}");
    assert!(!read.to_string().contains("orders failed") && !read["results"].to_string().contains("GET"), "{read}");
}

/// It may hold a password that nothing knows.
#[test]
fn an_agent_reads_no_text_of_an_imported_script() {
    const KEY: &str = "pasted-into-postman-1234";
    let f = Fixture::new();
    let imported = ImportedScripts { before: format!("// first\nconst key = '{KEY}';"), after: "pm.test('x')".into() };
    let hooks = || Hooks { imported: imported.clone(), ..Default::default() };
    let environment = req_core::environment_store::Environment { name: "dev".into(), ..Default::default() };
    f.environments("shop").save(&environment).unwrap();
    f.ws.write_request(&path("shop/orders"), &RequestDoc { hooks: hooks(), ..Default::default() }).unwrap();
    f.ws.write_folder_settings(&path("shop"), &FolderSettings { hooks: hooks(), ..Default::default() }).unwrap();
    for caller in [Caller::Mcp, Caller::Chat] {
        let ctx = f.context(caller);
        let request = run(&ctx, "read_request", json!({"path": "shop/orders"}));
        let folder = run(&ctx, "read_folder_settings", json!({"path": "shop"}));
        for notes in [&request["request"]["hooks"]["imported"], &folder["settings"]["hooks"]["imported"]] {
            assert_eq!(notes["before"], "(imported script, 2 lines, not run. Only the user can read it, in the app)", "{notes}");
            assert_eq!(notes["after"], "(imported script, 1 line, not run. Only the user can read it, in the app)", "{notes}");
        }
        // Neither does an answer to a write.
        let saved = run(&ctx, "save_request", json!({"path": "shop/orders", "request": {"docs": "x"}}));
        let settings = run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"base_url": "https://a.test"}}));
        assert!(![request, folder, saved, settings].iter().any(|answer| answer.to_string().contains(KEY)));
    }
    assert_eq!(f.ws.read_request(&path("shop/orders")).unwrap().hooks.imported, imported, "a write of an agent keeps it");
}
