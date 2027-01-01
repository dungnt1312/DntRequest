//! R5-4: whatever way a script gets at a secret, `HookOutcome::read` names it. What a hook has read decides later where
//! its requests may go.

use crate::hook_engine_types::*;
use crate::hook_test_host::*;
use crate::secret_mask::SecretSet;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const TOKEN: &str = "tok-of-the-shop";
const KEY: &str = "key=with&signs";

/// `in_url`, `in_header`, `in_body` and `in_method` stand in one place each, `elsewhere` in none.
fn secrets(carried: &[&str]) -> HookSecrets {
    let mut known = SecretSet::default();
    for (name, value) in [("in_url", KEY), ("in_header", TOKEN), ("in_body", "body-secret-1"), ("in_method", "SECRETVERB"), ("elsewhere", "other-secret-1")] {
        known.add(name, value);
    }
    HookSecrets { known, carried: carried.iter().map(|name| name.to_string()).collect() }
}

fn carrying() -> HookRequest {
    HookRequest {
        method: "SECRETVERB".into(),
        url: format!("https://api.example.com/items?{KEY}&page=2"),
        headers: vec![("Authorization".into(), format!("Bearer {TOKEN}")), ("Accept".into(), "text/plain".into())],
        body: HookBody::Text(r#"{"k":"body-secret-1"}"#.into()),
    }
}

#[track_caller]
fn read_by(input: HookInput) -> String {
    let outcome = run(input, &mut TestHost::default());
    assert_eq!(error_text(&outcome), "");
    outcome.read.into_iter().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_way_to_a_secret_of_the_request_counts_as_read() {
    let cases = [
        ("request.method", "in_method"),
        ("request.url", "in_url"),
        // The address is one text: here it gives the secret in pieces.
        ("request.query.get('key')", "in_url"),
        ("request.query.get('page')", "in_url"),
        ("request.headers.get('authorization')", "in_header"),
        ("request.headers.get('Accept')", ""),
        ("request.headers.get('none')", ""),
        ("request.body.text()", "in_body"),
        ("request.body.json()", "in_body"),
        ("[...request.headers.get('Authorization')].reverse().join('')", "in_header"),
        ("request", ""),
    ];
    for (expression, expected) in cases {
        for input in [before(&format!("const x = {expression}")), after(&format!("const x = {expression}"))] {
            assert_eq!(read_by(HookInput { request: carrying(), secrets: secrets(&[]), ..input }), expected, "{expression}");
        }
    }
    // To write is not to read, and what was read stays read.
    let writes = "request.headers.set('Authorization', 'x'); request.query.delete('page'); request.body.setText('x')";
    assert_eq!(read_by(HookInput { request: carrying(), secrets: secrets(&[]), ..before(writes) }), "");
    let failed = run(HookInput { request: carrying(), secrets: secrets(&[]), ..before("request.url; throw 1") }, &mut TestHost::default());
    assert!(failed.error.is_some() && failed.read.contains("in_url"));
}

#[test]
fn encoded_secrets_are_found() {
    let request = |value: String| HookRequest { headers: vec![("Authorization".into(), value)], ..request() };
    for value in [format!("Basic {}", STANDARD.encode(format!("me:{TOKEN}"))), format!("Basic {}", STANDARD.encode(TOKEN)), TOKEN.replace('-', "%2D")] {
        let input = HookInput { request: request(value.clone()), secrets: secrets(&[]), ..before("request.headers.get('Authorization')") };
        assert_eq!(read_by(input), "in_header", "{value}");
    }
    let mut known = SecretSet::default();
    known.add("pin", "4711");
    let input = HookInput { request: request(format!("Basic {}", STANDARD.encode("me:4711"))), secrets: HookSecrets { known, carried: Vec::new() }, ..before("request.headers.get('Authorization')") };
    assert_eq!(read_by(input), "pin");
}

/// Too short to look for, in a file or in the proxy: then any look at the request counts.
#[test]
fn a_secret_that_is_not_found_counts_with_every_read() {
    for expression in ["request.method", "request.url", "request.query.get('page')", "request.headers.get('Accept')", "request.body.text()", "response.text()", "response.headers.get('content-type')"] {
        let input = HookInput { request: carrying(), secrets: secrets(&["elsewhere", "in_header"]), ..after(expression) };
        assert!(read_by(input).split(' ').any(|name| name == "elsewhere"), "{expression}");
    }
    let input = HookInput { request: carrying(), secrets: secrets(&["elsewhere"]), ..after("response.status; request.headers.get('none')") };
    assert_eq!(read_by(input), "");
}

/// A server may repeat what it was sent, or tell another secret.
#[test]
fn a_secret_in_an_answer_counts_as_read() {
    let echo = HookResponse { headers: vec![("X-Echo".into(), TOKEN.into())], ..response(200, r#"{"got":"other-secret-1"}"#) };
    for (expression, expected) in [("response.text()", "elsewhere"), ("response.json()", "elsewhere"), ("response.headers.get('x-echo')", "in_header"), ("response.status", "")] {
        let input = HookInput { response: Some(echo.clone()), secrets: secrets(&[]), ..after(expression) };
        assert_eq!(read_by(input), expected, "{expression}");
    }
    // The test server answers with the path it was asked for.
    let input = |then: &str| HookInput { secrets: secrets(&[]), ..before(&format!("const answer = await send('body-secret-1'); {then}")) };
    assert_eq!((read_by(input("")), read_by(input("answer.json()"))), (String::new(), "in_body".to_string()));
}