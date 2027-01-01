//! Assertions and run conditions as a way to guess a secret: many comparisons per send, whose
//! results would tell an agent what a short secret is. Every such try is counted or refused.

mod common;

use common::{Fixture, path, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_assertions::Assertion;
use req_core::request_model::RequestDoc;
use req_core::secret_guess_guard::{GUESS_LOCKED, GUESS_REFUSED, is_locked, unlock_agents};
use req_core::send_gateway::{SendContext, send_saved};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PIN: &str = "4711";

/// Answers with the body `answer`.
fn server(answer: Value) -> (String, u16) {
    // Port 54711 would be a guess of the PIN by itself.
    let (server, port) = std::iter::repeat_with(|| tiny_http::Server::http("127.0.0.1:0").unwrap()).map(|server| (server.server_addr().to_ip().unwrap().port(), server)).find(|(port, _)| !port.to_string().contains(PIN)).map(|(port, server)| (server, port)).unwrap();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let _ = request.respond(tiny_http::Response::from_string(answer.to_string()));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

/// `dev` of `shop`: the secret `pin`, and what an agent may set itself: the visible halves `a`, `b`.
fn fixture() -> Fixture {
    let f = Fixture::new();
    let visible = |key: &str, value: &str| EnvVar { secret: false, ..EnvVar::new(key, value) };
    let variables = vec![EnvVar::new("pin", PIN), visible("a", "47"), visible("b", "11"), visible("c", "12")];
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    f
}

fn equals(at: &str, expected: &str) -> Value {
    json!({"subject": "body", "path": at, "operator": "equals", "expected": expected})
}

fn send(ctx: &ToolContext, url: &str, assertions: Vec<Value>, captures: Value) -> Result<Value, String> {
    let args = json!({"collection": "shop", "environment": "dev", "request": {"url": url, "assertions": assertions, "captures": captures}});
    req_core::api_tool_registry::default_registry().run(ctx, "send_request", &args).map_err(|e| format!("{e:#}"))
}

/// N4a: the arguments hold `{{a}}{{b}}` only; the result named the secret the two make.
#[test]
fn a_secret_put_together_from_visible_variables_is_a_counted_guess() {
    let (base, _) = server(json!({"ok": true}));
    let f = fixture();
    let ctx = f.context(Caller::Chat);
    assert!(send(&ctx, &base, vec![equals("$.ok", "{{a}}{{c}}")], json!([])).is_ok());
    for round in 1..=5 {
        assert!(!is_locked(&f.ws, Caller::Chat), "round {round}");
        let error = send(&ctx, &base, vec![equals("$.ok", "{{a}}{{c}}"), equals("$.ok", "{{a}}{{b}}")], json!([])).unwrap_err();
        assert!(error.contains(GUESS_REFUSED) && !error.contains("pin"), "{error}");
    }
    assert!(is_locked(&f.ws, Caller::Chat));
}

/// The user may run what an agent wrote; the result is in the log, where agents read it.
#[test]
fn the_result_of_a_users_send_shows_the_template_not_what_it_makes() {
    let (base, _) = server(json!({"ok": true}));
    let f = fixture();
    let assertions: Vec<Assertion> = serde_json::from_value(json!([equals("$.ok", "{{a}}{{b}}"), equals("$.ok", "{{a}}{{c}}"), equals("$.ok", "{{pin}}")])).unwrap();
    let sent = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| false)), &path("shop/x"), &RequestDoc { url: base, assertions, ..Default::default() }, Some("dev"), Caller::User);
    let expected: Vec<&str> = sent.record().tests.iter().map(|t| t.expected.as_str()).collect();
    assert_eq!(expected, ["{{a}}{{b}}", "4712", "{{pin}}"]);
}

/// N4b: a server of the agent spells its candidates in ways nobody recognises as the secret.
#[test]
fn another_spelling_of_a_secret_is_not_the_secret_and_candidates_are_counted() {
    let spellings = json!(["4.711e3", "04711", "+4711", 4711.0, " 4711", "4711.0", "4711e0"]);
    let (base, _) = server(json!({ "c": spellings }));
    let f = fixture();
    let ctx = f.context(Caller::Chat);
    let assertions = |from: usize| (from..7).map(|i| equals(&format!("$.c[{i}]"), "{{pin}}")).collect::<Vec<_>>();
    // Off the allowed hosts the one that reads as the secret is withheld as a whole.
    f.trusted("shop").set_allowed_hosts(vec![base.trim_start_matches("http://").into()]).unwrap();
    let out = send(&ctx, &base, assertions(0), json!([])).unwrap();
    let tests = out["tests"].as_array().unwrap();
    assert!(tests.iter().all(|t| t["passed"] == false), "{out}");
    let (compared, refused): (Vec<_>, Vec<_>) = tests.iter().partition(|t| t["error"].is_null());
    assert!(compared.len() < 5 && refused.iter().all(|t| t["error"] == GUESS_LOCKED), "at most as many candidates as hits: {out}");
    assert!(compared.iter().all(|t| t["actual"].as_str().unwrap().starts_with("(not shown")), "{out}");
    assert!(is_locked(&f.ws, Caller::Chat));
    // The same candidate again is no new guess.
    unlock_agents(f.ws.root());
    for _ in 0..8 {
        assert!(send(&ctx, &base, vec![equals("$.c[0]", "{{pin}}")], json!([])).is_ok());
    }
    assert!(!is_locked(&f.ws, Caller::Chat));
}

/// A long token is not found by trying, so checking one never locks anybody out.
#[test]
fn comparing_with_a_long_token_is_free() {
    let (base, port) = server(json!({"list": ["t-1", "t-2", "t-3", "t-4", "t-5", "t-6", "t-7"]}));
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let ctx = f.context(Caller::Chat);
    for i in 0..7 {
        send(&ctx, &base, vec![equals(&format!("$.list[{i}]"), "{{token}}")], json!([])).unwrap();
    }
    assert!(!is_locked(&f.ws, Caller::Chat));
}

/// The other way round: candidates written out for a field that holds the secret.
#[test]
fn candidates_for_a_field_that_holds_the_secret_are_counted_and_searching_a_text_is_not() {
    let (base, port) = server(json!({"pin": PIN, "text": format!("your pin is {PIN}")}));
    let f = fixture();
    f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    let ctx = f.context(Caller::Chat);
    let words: Vec<Value> = (0..9).map(|i| json!({"subject": "body", "operator": "contains", "expected": format!("word {i}")})).collect();
    assert!(send(&ctx, &base, words, json!([])).unwrap()["tests"].as_array().unwrap().iter().all(|t| t["error"].is_null()));
    assert!(!is_locked(&f.ws, Caller::Chat));
    let out = send(&ctx, &base, (0..9).map(|i| equals("$.pin", &format!("100{i}"))).collect(), json!([])).unwrap();
    assert_eq!(out["tests"].as_array().unwrap().iter().filter(|t| t["error"].is_null()).count(), 4, "{out}");
    assert!(is_locked(&f.ws, Caller::Chat));
}

/// A value that is only captured by this very send was no secret yet when the arguments were read.
#[test]
fn candidates_for_a_value_captured_in_the_same_send_get_no_verdict() {
    let (base, port) = server(json!({"otp": "8842", "ok": 1}));
    let f = fixture();
    f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    let ctx = f.context(Caller::Chat);
    let capture = json!([{"from": "body", "path": "$.otp", "into": "otp", "scope": "run"}]);
    let out = send(&ctx, &base, vec![equals("$.otp", "8841"), equals("$.otp", "8842"), equals("$.ok", "1")], capture).unwrap();
    // Which of them it was is not said either: neither by a verdict nor by a name.
    let tests = out["tests"].as_array().unwrap();
    assert!(tests.iter().all(|t| t["passed"] == false && t["error"] == GUESS_REFUSED), "{out}");
    assert!(!out["tests"].to_string().contains("otp") && !out["tests"].to_string().contains("884"), "{out}");
}

#[test]
fn an_agents_request_and_run_hold_a_limited_number_of_checks() {
    let (base, _) = server(json!({}));
    let f = fixture();
    let ctx = f.context(Caller::Chat);
    let many = |count: usize| (0..count).map(|i| equals("$.x", &format!("x{i}"))).collect::<Vec<_>>();
    send(&ctx, &base, many(50), json!([])).unwrap();
    assert!(send(&ctx, &base, many(51), json!([])).unwrap_err().contains("at most 50 assertions"));
    assert!(run_error(&ctx, "save_request", json!({"path": "shop/r/one", "request": {"assertions": many(51)}})).contains("at most 50 assertions"));
    // One written by hand or by the user is refused when the agent sends it.
    let doc = RequestDoc { url: base.clone(), assertions: serde_json::from_value(json!(many(51))).unwrap(), ..Default::default() };
    f.ws.write_request(&path("shop/big"), &doc).unwrap();
    assert!(run_error(&ctx, "send_request", json!({"path": "shop/big"})).contains("at most 50 assertions"));
    run(&ctx, "save_request", json!({"path": "shop/r/one", "request": {"url": base, "assertions": many(50)}}));
    assert!(run_error(&ctx, "run_collection", json!({"path": "shop/r", "environment": "dev", "iterations": 21})).contains("at most 1000 assertions"));
}

/// "Skipped" or "sent" is a verdict as well.
#[test]
fn a_run_condition_does_not_compare_a_secret() {
    let (base, _) = server(json!({}));
    let f = fixture();
    let ctx = f.context(Caller::Chat);
    for (name, condition) in [("1 wrong", json!({"variable": "pin", "equals": "0000"})), ("2 has one", json!({"variable": "pin"})), ("3 visible", json!({"variable": "a", "equals": "47"}))] {
        run(&ctx, "save_request", json!({"path": format!("shop/r/{name}"), "request": {"url": base, "run": {"only_if": condition}}}));
    }
    let out = run(&ctx, "run_collection", json!({"path": "shop/r", "environment": "dev"}));
    let outcomes: Vec<&str> = out["results"].as_array().unwrap().iter().map(|r| r["outcome"].as_str().unwrap()).collect();
    assert_eq!(outcomes, ["error", "passed", "passed"], "{out}");
    assert!(out["results"][0]["error"].as_str().unwrap().contains("secret variable"), "{out}");
}

/// The engine never backtracks, and a pattern that would need a lot of memory is refused.
#[test]
fn a_pattern_cannot_stall_the_app() {
    let (base, _) = server(json!({"text": "a".repeat(100_000)}));
    let f = fixture();
    let started = Instant::now();
    let matches = |pattern: &str| json!({"subject": "body", "path": "$.text", "operator": "matches", "expected": pattern});
    let out = send(&f.context(Caller::Chat), &base, vec![matches("^(a+)+$"), matches("^(a|a)*b$"), matches("(.*a){20}$")], json!([])).unwrap();
    assert_eq!(out["tests"].as_array().unwrap().iter().map(|t| t["passed"].as_bool().unwrap()).collect::<Vec<_>>(), [true, false, true]);
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert!(send(&f.context(Caller::Chat), &base, vec![matches("(a{1000}){1000}")], json!([])).is_err());
}
