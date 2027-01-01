//! Hooks where nobody watches: collection runs, schedules and the command line. Only approved ones run; what waits is said,
//! also by the exit code.

mod common;
mod hook_common;

use common::{path, run};
use hook_common::unattended::{cli, scheduled, wait_for};
use hook_common::{REQUEST, Shop, request, shop, with_header};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::collection_runner::{RunOptions, plan_run, run_collection};
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_model::RequestDoc;
use req_core::run_report::{RunOutcome, RunReport};
use req_core::run_report_export::{ReportFormat, export_report};
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::JobId;
use req_core::send_gateway::QuestionPurpose;
use serde_json::json;
use std::sync::Arc;

const SIGN: &str = "request.headers.set('X-Signed', '1')";

/// `shop/auth` with `orders` and, after it, `ping` without hooks.
fn two_requests(before: &str, after: &str) -> Shop {
    let shop = shop();
    shop.write(&request(before, after));
    shop.write_at("shop/auth/ping", &RequestDoc { url: "{{base}}/ping".into(), ..Default::default() });
    shop
}

fn run_as(shop: &Shop, caller: Caller) -> RunReport {
    let target = path("shop/auth");
    let plan = plan_run(&shop.f.ws, &target).unwrap();
    run_collection(&shop.ctx, &target, &plan, &RunOptions { environment: Some("dev".into()), ..Default::default() }, caller, |_| {}).unwrap()
}

#[test]
fn a_waiting_hook_exits_with_3() {
    let shop = two_requests(SIGN, "");
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let report = shop.f.dir.join("report.json");
    let (code, text) = cli(&shop, &["--report", "json", report.to_str().unwrap()]);
    assert_eq!(code, 3, "{text}");
    for part in ["A hook is waiting for your review: request before", "1 request not sent (a hook waits for your review): shop/auth/orders", "1 passed, 0 failed, 1 errors", "Approvals"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert_eq!(shop.paths(), ["/ping"], "the run goes on");
    let report: serde_json::Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(report["summary"]["needs_the_user"], json!({"captures": 0, "hook_writes": 0, "waiting_hooks": 1}));
    // The hook is all that was missing: no new approval of the run.
    shop.approve();
    assert_eq!(cli(&shop, &[]).0, 0);
    assert!(shop.got()[1].contains("x-signed: 1"));
}

/// A variable whose name only the running script knows.
#[test]
fn a_variable_of_a_hook_that_was_not_stored_exits_with_3() {
    let shop = two_requests("const name = 'ses' + 'sion'; vars.set(name, 'a-long-session-value')", "");
    shop.approve();
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let (code, text) = cli(&shop, &[]);
    assert!(code == 3 && text.contains("1 variable of a hook not stored (needs confirmation): shop/auth/orders") && text.contains("2 passed"), "{code}: {text}");
    assert!(!text.contains("a-long-session-value"));
}

/// Nothing starts without the yes to the run, so there is nothing to say about hooks.
#[test]
fn an_unapproved_plan_still_exits_with_2() {
    let shop = two_requests(SIGN, "");
    let (code, text) = cli(&shop, &[]);
    assert!(code == 2 && shop.got().is_empty(), "{code}: {text}");
    // And a script that changes after the yes takes that yes away, as any other change of the request.
    shop.approve();
    shop.f.approve_command_line("shop/auth", Some("dev"));
    assert_eq!(cli(&shop, &[]).0, 0);
    shop.write(&request("steal()", ""));
    let sent = shop.got().len();
    assert_eq!((cli(&shop, &[]).0, shop.got().len()), (2, sent));
}

#[test]
fn a_schedule_with_a_waiting_hook_sends_nothing() {
    let shop = two_requests(SIGN, "");
    let job = scheduled(&shop, REQUEST, false, "dev");
    let error = wait_for(&shop, &job).unwrap();
    assert!(error.starts_with("A hook is waiting for your review: request before") && shop.got().is_empty(), "{error}");
    let folder = two_requests(SIGN, "");
    let job = scheduled(&folder, "shop/auth", true, "dev");
    let error = wait_for(&folder, &job).unwrap();
    assert!(error.contains("1 of 2 requests failed") && error.contains("A hook is waiting for your review: shop/auth/orders"), "{error}");
    assert_eq!(folder.paths(), ["/ping"]);
}

#[test]
fn approving_a_run_approves_no_hook() {
    let shop = two_requests(SIGN, "console.log(1)");
    let question = prepare_approval(&shop.f.ws, &JobId::CommandLine { path: "shop/auth".into(), environment: Some("dev".into()) }).unwrap();
    // The user is told that the run has hooks, and that these wait.
    let hooks = &question.question.details.hooks;
    assert_eq!(*hooks, ["request before (waits for your review)", "request after (waits for your review)"]);
    question.commit(&shop.f.ws).unwrap();
    assert_eq!(shop.waiting().len(), 2);
    // Nor does the yes to the question of a run.
    let mut dev = shop.f.environments("shop").load("dev").unwrap();
    dev.policy = CallerPolicy { mcp: Some(Access::Ask), ..Default::default() };
    shop.f.environments("shop").save(&dev).unwrap();
    let report = run_as(&shop, Caller::Mcp);
    assert!(shop.asked.lock().unwrap().iter().any(|asked| matches!(asked.purpose, QuestionPurpose::Run { .. }) && asked.details.hooks.len() == 2));
    assert_eq!((report.summary().needs_the_user.waiting_hooks, shop.waiting().len()), (1, 2));
}

/// What a hook writes goes to the environment of the job, whatever the panel shows.
#[test]
fn a_schedule_uses_its_own_environment() {
    let shop = two_requests("vars.set('session', 'made-for-' + vars.get('stage'))", "");
    let store = shop.f.environments("shop");
    let variables = |stage: &str| vec![EnvVar { secret: false, ..EnvVar::new("base", shop.base.clone()) }, EnvVar { secret: false, ..EnvVar::new("stage", stage) }];
    store.save(&Environment { name: "test".into(), variables: variables("the-test-stage"), ..Default::default() }).unwrap();
    shop.approve();
    let job = scheduled(&shop, REQUEST, false, "test");
    assert_eq!(wait_for(&shop, &job), None);
    let session = |environment: &str| shop.f.environments("shop").load(environment).unwrap().variables.into_iter().find(|var| var.key == "session").map(|var| var.value);
    assert_eq!((session("test").as_deref(), session("dev")), (Some("made-for-the-test-stage"), None));
}

#[test]
fn a_failed_after_hook_fails_the_request() {
    let shop = two_requests("", "throw new Error('wrong answer')");
    shop.approve();
    let report = run_as(&shop, Caller::User);
    assert_eq!((report.results[0].outcome, report.results[0].status, report.is_success()), (RunOutcome::Failed, Some(200), false));
    assert_eq!(report.results[0].error.as_deref(), Some("Hook failed: request after: Line 1: wrong answer"));
    assert!(report.summary().needs_the_user.is_nothing());
    assert!(export_report(&report, ReportFormat::Junit).unwrap().contains("<failure message=\"Hook failed: request after"));
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let (code, text) = cli(&shop, &[]);
    assert!(code == 1 && text.contains("FAIL") && text.contains("wrong answer"), "{code}: {text}");
    let job = scheduled(&shop, REQUEST, false, "dev");
    assert!(wait_for(&shop, &job).unwrap().contains("Hook failed: request after"));
}

/// In a run of an agent a request counts by its answer. Whether a hook failed could tell it something about a secret.
#[test]
fn an_agent_reads_no_hook_failure_in_a_report() {
    let shop = two_requests("", "if (vars.get('token').length > 1) throw new Error('long')");
    shop.write_folder("shop", SIGN, "");
    shop.approve();
    let ctx = ToolContext { confirm_send: Arc::new(|_| true), log: Some(shop.log.clone()), ..shop.f.context(Caller::Mcp) };
    let report = run(&ctx, "run_collection", json!({"path": "shop/auth", "environment": "dev", "stop_on_failure": true}));
    assert_eq!((&report["success"], &report["summary"]["passed"], report["results"].as_array().unwrap().len()), (&json!(true), &json!(2), 2), "{report}");
    assert!(report["hooks"].as_str().unwrap().contains("only the user") && !report.to_string().contains("long"), "{report}");
    // The same report as the user has it.
    let stored = req_core::run_report::load_report(&shop.f.ws, report["id"].as_str().unwrap()).unwrap();
    assert!(!stored.is_success() && stored.results[0].hook_error.is_some());
    // What waits is told: it depends on no secret, and only the user can change it.
    shop.write(&with_header(request(SIGN, ""), "X-A", "1"));
    let report = run(&ctx, "run_collection", json!({"path": "shop/auth", "environment": "dev"}));
    assert_eq!((&report["success"], &report["summary"]["needs_the_user"]["waiting_hooks"]), (&json!(false), &json!(1)), "{report}");
}
