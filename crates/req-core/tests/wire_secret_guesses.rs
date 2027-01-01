//! Guesses that only become the secret when the request is made: the URL parser tidies a path, header names lose their
//! capitals, a Basic pair is encoded. An echo of an allowed host would come back under the name of the secret.

mod common;

use common::{Fixture, echo_server};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::request_model::RequestDoc;
use req_core::secret_guess_guard::{GUESS_REFUSED, is_locked, unlock_agents};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::{Value, json};
use std::sync::Arc;

/// `dev` of `shop` with secrets of the user, and `rows` an agent stored; the echo server is an allowed host.
fn fixture(rows: &[(&str, &str)]) -> Fixture {
    let (base, port, _) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let mut dev = f.environments("shop").load("dev").unwrap();
    let own = [("password", "hunter22"), ("route", "abcd/efgh"), ("phrase", "ab cd/12"), ("pair", "Ym9iOngx"), ("line", "x-key: 77")];
    dev.variables.extend(own.iter().chain(rows).map(|(key, value)| EnvVar::new(*key, *value)));
    f.environments("shop").save(&dev).unwrap();
    f
}

fn send(ctx: &ToolContext, request: &Value) -> Result<String, String> {
    let args = json!({"collection": "shop", "environment": "dev", "request": request});
    default_registry().run(ctx, "send_request", &args).map(|answer| answer.to_string()).map_err(|error| format!("{error:#}"))
}

fn header(name: &str, value: &str) -> Value {
    json!({"url": "{{base}}/x", "headers": [{"key": name, "value": value}]})
}

fn url(url: &str) -> Value {
    json!({"url": url})
}

fn assert_refused(f: &Fixture, requests: &[Value]) {
    let ctx = f.context(Caller::Chat);
    let missed: Vec<String> = requests
        .iter()
        .filter_map(|request| {
            unlock_agents(f.ws.root());
            let answers: Vec<_> = (0..5).map(|_| send(&ctx, request)).collect();
            let refused = answers.iter().all(|answer| answer.as_ref().is_err_and(|error| error.contains(GUESS_REFUSED)));
            (!refused || !is_locked(&f.ws, Caller::Chat)).then(|| format!("{request}: {:?}", answers[0]))
        })
        .collect();
    unlock_agents(f.ws.root());
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn what_the_app_tidies_up_is_checked_as_it_goes_out() {
    let literal = [header("HUNTER22", "1"), header("X-Key", "77"), url("{{base}}/abcd/./efgh"), url("{{base}}/abcd/x/../efgh"), url("{{base}}/abcd/%2E/efgh"), url("{{base}}/abcd\\efgh"), url("http://HUNTER22.test/")];
    assert_refused(&fixture(&[]), &literal);
    let f = fixture(&[("up", "HUNTER22"), ("up_a", "HUNT"), ("up_b", "ER22"), ("dots", "abcd/./efgh"), ("front", "abcd"), ("back", "efgh"), ("user", "bob"), ("x1", "x1")]);
    assert_refused(
        &f,
        &[
            header("{{up_a}}{{up_b}}", "1"),
            header("{{up}}", "1"),
            url("{{base}}/{{dots}}"),
            url("{{base}}/{{front}}/./{{back}}"),
            url("http://{{up}}.test/"),
            // Full-width letters, which a host name loses.
            url("http://\u{ff48}unter22.test/"),
            // `+` is a space in a query.
            url("{{base}}/x?q=ab+cd/12"),
            json!({"url": "{{base}}/x", "auth": {"type": "basic", "username": "bob", "password": "x1"}}),
            json!({"url": "{{base}}/x", "auth": {"type": "basic", "username": "{{user}}", "password": "{{x1}}"}}),
            // Naming the secret somewhere else is no excuse.
            json!({"url": "{{base}}/{{password}}", "headers": [{"key": "{{up}}", "value": "{{password}}"}]}),
            json!({"url": "{{base}}/{{front}}/./{{back}}", "headers": [{"key": "X-Route", "value": "{{route}}"}]}),
        ],
    );
}

#[test]
fn pieces_of_every_kind_are_checked() {
    let f = fixture(&[("p1", "hun"), ("p2", "te"), ("p3", "r22")]);
    let mut dev = f.environments("shop").load("dev").unwrap();
    dev.variables.push(EnvVar { secret: false, ..EnvVar::new("open", "ter22") });
    f.environments("shop").save(&dev).unwrap();
    let post = |body: Value| json!({"url": "{{base}}/x", "method": "POST", "body": body});
    let part = |key: &str, value: &str, kind: &str| post(json!({"type": "multipart", "parts": [{"key": key, "value": value, "type": kind}]}));
    assert_refused(
        &f,
        &[
            url("{{base}}/{{p1}}{{p2}}{{p3}}"),
            url("{{base}}/{{p1}}{{open}}"),
            url("{{base}}/%48unter22/hun%74e{{p3}}"),
            header("Cookie", "sid={{p1}}{{p2}}{{p3}}"),
            header("X-{{p1}}{{p2}}{{p3}}", "1"),
            // Base64 and hexadecimal of the secret.
            header("X-A", "aHVudGVyMjI="),
            header("X-A", "68756E7465723232"),
            part("{{p1}}{{p2}}{{p3}}", "1", "text"),
            part("a", "{{p1}}{{p2}}{{p3}}", "text"),
            part("a", "shop/hunter22", "file"),
            post(json!({"type": "graphql", "query": "{ a }", "variables": "{\"q\": \"\\u0068un{{p2}}{{p3}}\"}"})),
            post(json!({"type": "raw", "text": "&#104;un{{p2}}{{p3}}"})),
        ],
    );
}

/// By its own name a secret may go everywhere, whatever the app makes of the text around it.
#[test]
fn a_secret_by_its_name_is_never_a_guess() {
    let f = fixture(&[]);
    let ctx = f.context(Caller::Chat);
    for request in [
        url("{{base}}/{{route}}"),
        url("{{base}}/x/../{{route}}/./z"),
        url("{{base}}/x?q={{phrase}}"),
        json!({"url": "{{base}}/x", "params": [{"key": "q", "value": "{{phrase}}"}]}),
        json!({"url": "{{base}}/x", "params": [{"key": "{{password}}", "value": "{{password}}"}], "settings": {"encode_url": false}}),
        header("{{password}}", "{{password}}"),
        header("Authorization", "Basic {{pair}}"),
        header("X-Line", "{{line}}"),
        json!({"url": "{{base}}/x", "auth": {"type": "bearer", "token": "{{password}}"}}),
        json!({"url": "{{base}}/x", "auth": {"type": "basic", "username": "{{password}}", "password": "{{route}}"}}),
        json!({"url": "{{base}}/x", "method": "POST", "body": {"type": "form", "fields": [{"key": "a", "value": "{{phrase}}"}]}}),
    ] {
        for _ in 0..6 {
            let answer = send(&ctx, &request).unwrap_or_else(|error| panic!("{request}: {error}"));
            assert!(!answer.contains("hunter22") && !answer.contains("abcd/efgh"), "{request}: {answer}");
        }
    }
    assert!(!is_locked(&f.ws, Caller::Chat));
}

/// The start, the end or the length of a secret tells nothing.
#[test]
fn only_the_whole_secret_is_a_hit() {
    let (halves, none) = (fixture(&[("a", "hunt"), ("b", "er2")]), fixture(&[]));
    for (f, text) in [(&halves, "{{a}}{{b}}"), (&halves, "{{a}}{{b}}3"), (&halves, "{{a}}{{b}}x2"), (&none, "unter22"), (&none, "hunter2"), (&none, "hunter23"), (&none, "xxxxxxxx")] {
        let ctx = f.context(Caller::Chat);
        let answer = send(&ctx, &url(&format!("{{{{base}}}}/x?q={text}"))).unwrap();
        assert!(!answer.contains("{{password}}"), "{answer}");
    }
}

/// The user's own sends and approved schedules are sent as they are.
#[test]
fn only_agents_are_checked() {
    let f = fixture(&[("a", "hunt"), ("b", "er22")]);
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    let doc = RequestDoc { url: "{{base}}/{{a}}{{b}}/abcd/./efgh".into(), ..Default::default() };
    let path = ItemPath::parse("shop/x").unwrap();
    for (caller, sent) in [(Caller::User, true), (Caller::Schedule, true), (Caller::Chat, false), (Caller::Mcp, false)] {
        let outcome = send_saved(&ctx, &path, &doc, Some("dev"), caller);
        assert_eq!(matches!(outcome, SendOutcome::Sent { .. }), sent, "{caller}: {outcome:?}");
        let row = serde_json::to_string(outcome.record()).unwrap();
        assert!(sent || !row.contains("{{password}}") && !row.contains("{{route}}"), "a refusal names no secret: {row}");
    }
}

/// A literal that was a secret of another environment, `Environment` without variables included.
#[test]
fn without_an_environment_the_check_runs_too() {
    let f = fixture(&[]);
    let base = f.environments("shop").load("dev").unwrap().vars()["base"].clone();
    let ctx = f.context(Caller::Chat);
    f.environments("shop").save(&Environment { name: "empty".into(), ..Default::default() }).unwrap();
    let args = json!({"collection": "shop", "environment": "empty", "request": {"url": format!("{base}/abcd/./efgh")}});
    let error = format!("{:#}", default_registry().run(&ctx, "send_request", &args).unwrap_err());
    assert!(error.contains(GUESS_REFUSED), "{error}");
}
