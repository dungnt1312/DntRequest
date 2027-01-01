//! A captured value under 4 characters cannot be hidden, so it is kept visible instead of failing the request: for one run and in
//! the environment. A secret with that name, a cookie and a credential header never become visible.

mod common;

use common::{Fixture, path, run};
use req_core::agent_approval_settings::AgentApprovals;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_captures::Capture;
use req_core::request_model::RequestDoc;
use serde_json::{Value, json};

/// `/id/<n>` answers with that number, a cookie and a header with a short value; everything with its own path.
fn server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let id = request.url().strip_prefix("/id/").and_then(|id| id.parse::<u64>().ok());
            let header = |key: &str, value: &str| tiny_http::Header::from_bytes(key, value).unwrap();
            let body = json!({"data": {"n": id}, "path": request.url()}).to_string();
            let _ = request.respond(tiny_http::Response::from_string(body).with_header(header("Set-Cookie", "sid=q7z")).with_header(header("X-Auth-Token", "k9w")));
        }
    });
    base
}

/// Everything of "Agent approvals" on Allow; `dev` has `base` and `rows`.
fn shop(rows: Vec<EnvVar>) -> (Fixture, ToolContext) {
    let f = Fixture::new();
    f.set_approvals(AgentApprovals::RELAXED);
    let base = EnvVar { secret: false, ..EnvVar::new("base", server()) };
    f.environments("shop").save(&Environment { name: "dev".into(), variables: [vec![base], rows].concat(), ..Default::default() }).unwrap();
    let ctx = f.context(Caller::Mcp);
    (f, ctx)
}

fn save(f: &Fixture, at: &str, url: &str, capture: Option<Value>) {
    let captures: Vec<Capture> = capture.into_iter().map(|rule| serde_json::from_value(rule).unwrap()).collect();
    f.ws.write_request(&path(at), &RequestDoc { url: format!("{{{{base}}}}{url}"), captures, ..Default::default() }).unwrap();
}

fn number(into: &str, scope: &str) -> Option<Value> {
    Some(json!({"from": "body", "path": "$.data.n", "into": into, "scope": scope}))
}

fn row(f: &Fixture, name: &str) -> Option<(String, bool)> {
    f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == name).map(|v| (v.value, v.secret))
}

fn run_flow(ctx: &ToolContext) -> Value {
    run(ctx, "run_collection", json!({"path": "shop/flow", "environment": "dev"}))
}

fn send(ctx: &ToolContext, at: &str) -> Value {
    run(ctx, "send_request", json!({"path": at, "environment": "dev"}))
}

#[test]
fn a_short_value_passes_visibly_between_the_requests_of_a_run() {
    let (f, ctx) = shop(Vec::new());
    save(&f, "shop/flow/1 make", "/id/42", number("run_n", "run"));
    save(&f, "shop/flow/2 use", "/at/{{run_n}}", None);
    let report = run_flow(&ctx);
    assert_eq!((&report["success"], &report["results"][0]["outcome"]), (&json!(true), &json!("passed")), "{report}");
    assert!(report["results"][1]["url"].as_str().unwrap().ends_with("/at/42"), "{report}");
    let note = report["results"][0]["note"].as_str().unwrap();
    assert!(note.starts_with("capture into run_n: ") && note.contains("visible") && note.contains("too short to hide"), "{note}");
    assert_eq!(row(&f, "run_n"), None, "for the run only");
}

/// Ids grow and shrink: each one is hidden or visible by its own length.
#[test]
fn a_later_short_value_replaces_a_longer_one_of_the_same_run() {
    let (f, ctx) = shop(Vec::new());
    save(&f, "shop/flow/1 long", "/id/73125", number("run_n", "run"));
    save(&f, "shop/flow/2 short", "/id/7", number("run_n", "run"));
    save(&f, "shop/flow/3 use", "/at/{{run_n}}", None);
    let report = run_flow(&ctx);
    assert_eq!(report["success"], true, "{report}");
    assert!(report["results"][0]["note"].is_null() && report["results"][2]["url"].as_str().unwrap().ends_with("/at/7"), "{report}");
    assert!(report["results"][0]["url"].as_str().unwrap().ends_with("/id/{{run_n}}"), "the longer one is still hidden: {report}");
}

#[test]
fn a_short_value_becomes_a_visible_variable_of_the_environment() {
    let (f, ctx) = shop(Vec::new());
    save(&f, "shop/make", "/id/42", number("order", "environment"));
    let out = send(&ctx, "shop/make");
    assert!(out["captures"][0]["error"].is_null() && out["captures"][0]["note"].as_str().unwrap().contains("too short to hide"), "{out}");
    assert_eq!(row(&f, "order"), Some(("42".into(), false)));
    // Long enough to hide: a secret as ever, also in place of the visible one.
    save(&f, "shop/make", "/id/73125", number("order", "environment"));
    let out = send(&ctx, "shop/make");
    assert!(out["captures"][0]["note"].is_null() && !out.to_string().contains("73125"), "{out}");
    assert!(out["body"].as_str().unwrap().contains("\"n\":{{order}}"), "{out}");
    assert_eq!(row(&f, "order"), Some(("73125".into(), true)));
}

#[test]
fn a_secret_a_cookie_and_a_credential_header_never_become_visible() {
    let (f, ctx) = shop(vec![EnvVar::new("pin", "an-old-secret")]);
    let taken = |from: &str, at: &str| Some(json!({"from": from, "path": at, "into": "taken", "scope": "run"}));
    for rule in [number("pin", "environment"), number("pin", "run"), taken("cookie", "sid"), taken("header", "X-Auth-Token")] {
        save(&f, "shop/make", "/id/42", rule.clone());
        let out = send(&ctx, "shop/make");
        assert!(out["captures"][0]["error"].as_str().unwrap().contains("too short to keep as a secret") && out["captures"][0]["note"].is_null(), "{rule:?}: {out}");
        assert!(!out.to_string().contains("q7z") && !out.to_string().contains("k9w"), "{out}");
    }
    assert_eq!(row(&f, "pin"), Some(("an-old-secret".into(), true)));
}
