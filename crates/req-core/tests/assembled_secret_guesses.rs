//! A guess in pieces: an agent stores the halves of a candidate as secrets of its own and sends them side by side. An
//! echo would come back as `{{password}}` instead of `{{a}}{{b}}` when the guess is right, so such a request is refused and counted.

mod common;

use common::{Fixture, echo_server};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::environment_store::{EnvVar, Environment};
use req_core::secret_guess_guard::{GUESS_REFUSED, is_locked, take_alerts, unlock_agents};
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard, PoisonError};

const PASSWORD: &str = "hunter22";

/// Alerts are taken by whoever asks first, so the tests of this file run one at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `dev` of `shop` with the user's `password` and `rows`; the echo server is an allowed host.
fn fixture(rows: &[(&str, &str)]) -> Fixture {
    let (base, port, _) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let mut dev = f.environments("shop").load("dev").unwrap();
    dev.variables.extend([("password", PASSWORD)].iter().chain(rows).map(|(key, value)| EnvVar::new(*key, *value)));
    f.environments("shop").save(&Environment { ..dev }).unwrap();
    f
}

fn send(ctx: &ToolContext, request: Value) -> Result<String, String> {
    let args = json!({"collection": "shop", "environment": "dev", "request": request});
    default_registry().run(ctx, "send_request", &args).map(|answer| answer.to_string()).map_err(|error| format!("{error:#}"))
}

fn get(query: &str) -> Value {
    json!({"url": format!("{{{{base}}}}/x?q={query}")})
}

#[test]
fn halves_that_make_a_secret_are_a_counted_guess() {
    let (_one, f) = (alone(), fixture(&[("a", "hunt"), ("b", "er22"), ("c", "er23")]));
    let ctx = f.context(Caller::Chat);
    // A wrong guess is sent, and the answer shows the names it was made of.
    let answer = send(&ctx, get("{{a}}{{c}}")).unwrap();
    assert!(answer.contains("{{a}}{{c}}") && !is_locked(&f.ws, Caller::Chat), "{answer}");
    for left in [4, 3, 2, 1, 0] {
        assert!(!is_locked(&f.ws, Caller::Chat));
        let error = send(&ctx, get("{{a}}{{b}}")).expect_err("the right one tells it is right");
        assert!(error.contains(GUESS_REFUSED) && !error.contains("password"), "{left}: {error}");
    }
    assert!(is_locked(&f.ws, Caller::Chat));
    let told: Vec<_> = take_alerts().into_iter().filter(|alert| alert.root == f.ws.root()).collect();
    assert!(told.len() == 5 && told.iter().all(|alert| alert.name == "password" && alert.collection.as_deref() == Some("shop")), "{told:?}");
}

#[test]
fn it_is_found_wherever_and_however_it_is_put_together() {
    let _one = alone();
    let f = fixture(&[("a", "hunt"), ("b", "er22"), ("wide_a", "--hunt"), ("wide_b", "er22--"), ("tab", "hunt\t"), ("end", "ter22"), ("start", "hunter2"), ("pair", "bob1:er22"), ("bob", "bob1")]);
    let ctx = f.context(Caller::Chat);
    let body = |text: &str| json!({"url": "{{base}}/x", "method": "POST", "body": {"type": "raw", "text": text}});
    for request in [
        get("hun{{end}}"),
        get("{{start}}2"),
        get("{{wide_a}}{{wide_b}}"),
        // As the server reads it, and as the URL parser does: it drops tabs and line breaks.
        get("%68un{{end}}"),
        json!({"url": "{{base}}/{{b}}/hun\n{{end}}"}),
        json!({"url": "{{base}}/{{tab}}{{b}}"}),
        json!({"url": "{{base}}/x", "params": [{"key": "q", "value": "{{tab}}{{b}}"}], "settings": {"encode_url": false}}),
        json!({"url": "{{base}}/{{a}}{{b}}"}),
        json!({"url": "{{base}}/x", "headers": [{"key": "X-Try", "value": "{{a}}{{b}}"}]}),
        json!({"url": "{{base}}/x", "params": [{"key": "q", "value": "{{a}}{{b}}"}]}),
        json!({"url": "{{base}}/x", "auth": {"type": "basic", "username": "{{bob}}", "password": "{{b}}"}}),
        body("{\"q\": \"{{a}}{{b}}\"}"),
        body("\\u0068un{{end}}"),
        body("%252568un{{end}}"),
        json!({"url": "{{base}}/x", "auth": {"type": "api_key", "key": "k", "value": "hun\t{{end}}", "in_query": true}, "settings": {"encode_url": false}}),
        json!({"url": "{{base}}/x", "assertions": [{"subject": "body", "operator": "equals", "expected": "{{a}}{{b}}"}]}),
    ] {
        unlock_agents(f.ws.root());
        let answer = send(&ctx, request.clone());
        assert!(answer.as_ref().is_err_and(|error| error.contains(GUESS_REFUSED)), "{request}: {answer:?}");
    }
    unlock_agents(f.ws.root());
}

/// Servers decode what they get once and the app looks for secrets in the decoded answer as well, so more than one layer counts.
#[test]
fn text_that_only_becomes_the_secret_on_its_way_is_refused() {
    let _one = alone();
    let f = fixture(&[("joined", "abc=def1"), ("rows", "k1=v&k2=w"), ("bearer", "Bearer abc12345"), ("spaced", "abc ")]);
    let ctx = f.context(Caller::Chat);
    let api_key = |key: &str, value: &str| json!({"type": "api_key", "key": key, "value": value, "in_query": true});
    for request in [
        get("%2568unter22"),
        get("%5Cu0068unter22"),
        json!({"url": "{{base}}/x", "method": "POST", "body": {"type": "raw", "text": "%252568unter22"}}),
        json!({"url": "{{base}}/x", "auth": api_key("k", "hunt\ter22"), "settings": {"encode_url": false}}),
        json!({"url": "{{base}}/x", "params": [{"key": "abc", "value": "def1"}]}),
        json!({"url": "{{base}}/x", "params": [{"key": "k1", "value": "v"}, {"key": "k2", "value": "w"}]}),
        json!({"url": "{{base}}/x", "method": "POST", "body": {"type": "form", "fields": [{"key": "abc", "value": "def1"}]}}),
        json!({"url": "{{base}}/x", "auth": {"type": "bearer", "token": "abc12345"}}),
        // The sender trims names and the token, after the variables are filled in.
        json!({"url": "{{base}}/x", "params": [{"key": "abc ", "value": "def1"}]}),
        json!({"url": "{{base}}/x", "params": [{"key": "{{spaced}}", "value": "def1"}]}),
        json!({"url": "{{base}}/x", "method": "POST", "body": {"type": "form", "fields": [{"key": " abc ", "value": "def1"}]}}),
        json!({"url": "{{base}}/x", "auth": api_key("abc ", "def1")}),
        json!({"url": "{{base}}/x", "auth": {"type": "bearer", "token": " abc12345"}}),
    ] {
        unlock_agents(f.ws.root());
        let answer = send(&ctx, request.clone());
        assert!(answer.as_ref().is_err_and(|error| error.contains(GUESS_REFUSED)), "{request}: {answer:?}");
    }
    unlock_agents(f.ws.root());
    // Kept as a secret first: one variable whose tab the URL parser drops.
    let session = ChatWriteSession::new(f.context(Caller::Chat), false, SharedJournal::default(), 1);
    let store = |value: &str| session.run("1", "set_environment_variable", &json!({"collection": "shop", "environment": "dev", "key": "x", "value": value}));
    assert!(store("hunt\ter23").is_ok());
    for value in ["hunt\ter22", "hunt\r\ner22", "%2568unter22"] {
        assert!(store(value).is_err_and(|error| error.to_string().starts_with(GUESS_REFUSED)), "{value:?}");
    }
    unlock_agents(f.ws.root());
}

/// What a request with the user's own secrets looks like stays allowed.
#[test]
fn naming_secrets_is_no_guess() {
    let _one = alone();
    let f = fixture(&[
        // Holds the password itself, and the same as Base64 that ends in the middle of a word.
        ("url", "db://bob:hunter22@db"),
        ("basic", "Ym9iOmh1bnRlcjIy"),
        ("twin", PASSWORD),
        // Too long to be found by trying: a header kept whole beside its token.
        ("key", "0123456789abcdef"),
        ("header", "Bearer 0123456789abcdef"),
    ]);
    let ctx = f.context(Caller::Chat);
    for request in [
        get("{{password}}"),
        get("{{password}}{{password}}-{{twin}}"),
        get("{{url}}"),
        json!({"url": "{{base}}/{{basic}}/x", "headers": [{"key": "Authorization", "value": "Basic {{basic}}"}]}),
        json!({"url": "{{base}}/x", "headers": [{"key": "Authorization", "value": "Bearer {{key}}"}]}),
        json!({"url": "{{base}}/x", "auth": {"type": "basic", "username": "bob", "password": "{{password}}"}}),
    ] {
        let answer = send(&ctx, request.clone()).unwrap_or_else(|error| panic!("{request}: {error}"));
        assert!(!answer.contains(PASSWORD) && !answer.contains("0123456789abcdef"), "{answer}");
    }
    assert!(!take_alerts().iter().any(|alert| alert.root == f.ws.root()));
}
