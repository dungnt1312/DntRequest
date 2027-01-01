//! R6-3: what a hook sent or wrote and what became of it. A run that skipped something says so and is no success.

mod common;
mod hook_common;

use common::{TOKEN, path, run};
use hook_common::unattended::{cli, scheduled, wait_for};
use hook_common::{REQUEST, Shop, answering, hooks, request, shop, shop_on};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::collection_runner::{RunOptions, plan_run, run_collection};
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::RequestDoc;
use req_core::run_report::RunReport;
use req_core::run_report_export::{ReportFormat, export_report};
use serde_json::json;
use std::sync::Arc;

const LOGIN: &str = "shop/auth/login";
const VALUE: &str = "value-from-login-1234567";
const SENDS: &str = "try { await send('auth/login') } catch {}";

fn capture(into: &str) -> Capture {
    serde_json::from_value(json!({"into": into, "scope": CaptureScope::Environment, "source": "body", "path": "$.t"})).unwrap()
}

/// `login` answers a value; `orders` sends `login` with a hook.
fn login_shop(login: RequestDoc) -> Shop {
    let shop = shop_on(answering(|_| (200, json!({"t": VALUE}).to_string())));
    shop.write_at(LOGIN, &RequestDoc { url: "{{base}}/login".into(), ..login });
    shop.write(&request(SENDS, ""));
    shop.approve();
    shop
}

fn stored(shop: &Shop, name: &str) -> Option<String> {
    shop.f.environments("shop").load("dev").unwrap().variables.into_iter().find(|var| var.key == name).map(|var| var.value)
}

/// Only `orders`, so that nothing but its hook sends `login`.
fn run_orders(shop: &Shop, caller: Caller) -> RunReport {
    let target = path("shop/auth");
    let options = RunOptions { environment: Some("dev".into()), only: Some([REQUEST.to_string()].into()), ..Default::default() };
    run_collection(&shop.ctx, &target, &plan_run(&shop.f.ws, &target).unwrap(), &options, caller, |_| {}).unwrap()
}

#[test]
fn a_run_tells_of_a_capture_that_waits_in_a_request_of_a_hook() {
    let shop = login_shop(RequestDoc { captures: vec![capture("session")], ..Default::default() });
    let report = run_orders(&shop, Caller::User);
    let note = report.results[0].note.clone().unwrap_or_default();
    assert!(note.contains("request before: auth/login: \"session\" was not kept") && !report.is_success(), "{note}");
    assert_eq!((report.summary().needs_the_user.left_out_by_hooks, stored(&shop, "session")), (1, None));
    let junit = export_report(&report, ReportFormat::Junit).unwrap();
    assert!(junit.contains("auth/login") && !junit.contains(VALUE), "{junit}");
}

/// The hook of the request would sign it, say. Without a yes to it the request does not go out in a run, whoever sends it.
#[test]
fn a_run_does_not_send_a_request_of_a_hook_whose_own_hook_waits() {
    let shop = login_shop(RequestDoc::default());
    shop.write_at(LOGIN, &RequestDoc { url: "{{base}}/login".into(), hooks: hooks("request.headers.set('X-Signed', '1')", ""), ..Default::default() });
    assert_eq!(shop.waiting_at(LOGIN).len(), 1);
    let report = run_orders(&shop, Caller::User);
    let note = report.results[0].note.clone().unwrap_or_default();
    assert!(note.contains("auth/login was not sent: A hook is waiting for your review: request before") && !report.is_success(), "{note}");
    assert_eq!(shop.paths(), ["/orders"]);
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let (code, text) = cli(&shop, &[]);
    assert!(code == 3 && text.contains("request before: auth/login was not sent: A hook is waiting"), "{code}: {text}");
    assert_eq!(shop.paths(), ["/orders", "/orders"]);
}

#[test]
fn a_secret_a_hook_could_not_replace_exits_with_3() {
    let shop = shop();
    shop.write(&request("vars.set('token', 'a-new-token-value-1')", ""));
    shop.approve();
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let (code, text) = cli(&shop, &[]);
    assert!(code == 3 && text.contains("request before: the secret variable \"token\" already has a value and was not overwritten"), "{code}: {text}");
    assert!(!text.contains("a-new-token-value-1") && !text.contains(TOKEN), "{text}");
    assert_eq!(stored(&shop, "token").as_deref(), Some(TOKEN));
    let (code, text) = cli(&shop, &["--allow-overwrite-secrets"]);
    assert_eq!((code, stored(&shop, "token").as_deref()), (0, Some("a-new-token-value-1")), "{text}");
}

/// A script that catches the error hides it from everybody else.
#[test]
fn a_write_that_was_refused_and_caught_exits_with_3() {
    let shop = shop();
    shop.write(&request("try { vars.set('a b', 'value-made-by-a-hook') } catch {}", ""));
    shop.approve();
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let (code, text) = cli(&shop, &[]);
    assert!(code == 3 && text.contains("request before: a variable was not kept") && !text.contains("value-made-by-a-hook"), "{code}: {text}");
    // One that is not caught fails the request, as any error of a script.
    shop.write(&request("vars.set('a b', 'value-made-by-a-hook')", ""));
    shop.approve();
    shop.f.approve_command_line("shop/auth", Some("dev"));
    assert_eq!(cli(&shop, &[]).0, 1);
}

/// The same for a capture of the request the hook sends.
#[test]
fn a_secret_a_request_of_a_hook_could_not_replace_exits_with_3() {
    let shop = login_shop(RequestDoc { captures: vec![capture("token")], ..Default::default() });
    // The yes to the run covers the capture.
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let (code, text) = cli(&shop, &[]);
    assert!(code == 3 && text.contains("request before: auth/login: the secret variable \"token\" already has a value"), "{code}: {text}");
    assert_eq!(stored(&shop, "token").as_deref(), Some(TOKEN));
    let job = scheduled(&shop, REQUEST, false, "dev");
    assert!(wait_for(&shop, &job).unwrap_or_default().contains("auth/login was not sent"));
}

/// A capture that found nothing: the request passed, and later ones go on with the old value.
#[test]
fn a_run_tells_of_a_capture_that_failed_in_a_request_of_a_hook() {
    let missing = Capture { path: "$.nothing".into(), ..capture("session") };
    let shop = login_shop(RequestDoc { captures: vec![missing], ..Default::default() });
    let report = run_orders(&shop, Caller::User);
    assert!(report.results[0].note.as_ref().is_some_and(|note| note.contains("auth/login: capture into session")) && !report.is_success(), "{report:?}");
}

/// The hook that fails because of it does not hide it.
#[test]
fn a_failed_hook_still_tells_what_was_left_out() {
    let shop = login_shop(RequestDoc { captures: vec![capture("token")], ..Default::default() });
    shop.write(&request("await send('auth/login'); throw new Error('no session')", ""));
    shop.approve();
    shop.f.approve_command_line("shop/auth", Some("dev"));
    let (code, text) = cli(&shop, &[]);
    assert!(code == 3 && text.contains("ERROR") && text.contains("already has a value"), "{code}: {text}");
}

/// Whether a script sent something may depend on a secret.
#[test]
fn an_agent_reads_nothing_of_it() {
    let shop = login_shop(RequestDoc { captures: vec![capture("session")], ..Default::default() });
    let ctx = ToolContext { confirm_send: Arc::new(|_| true), log: Some(shop.log.clone()), ..shop.f.context(Caller::Mcp) };
    let report = run(&ctx, "run_collection", json!({"path": "shop/auth", "environment": "dev", "requests": [REQUEST]}));
    assert!(report["success"] == true && !report.to_string().contains("left_out") && !report["results"].to_string().contains("login"), "{report}");
    let stored = req_core::run_report::load_report(&shop.f.ws, report["id"].as_str().unwrap()).unwrap();
    assert!(!stored.is_success() && stored.results[0].left_out_by_hooks == 1, "the user has it: {stored:?}");
}
