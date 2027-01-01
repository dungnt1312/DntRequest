//! M8: the question must say where a request really goes and what it carries.

mod common;

use common::Fixture;
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_model::{KeyValue, RequestBody, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, SendQuestion, send};
use std::sync::{Arc, Mutex};

/// What an MCP agent that must ask is asked for `doc`; the answer is no.
fn asked(variables: Vec<EnvVar>, allowed: &[&str], doc: RequestDoc) -> SendQuestion {
    let f = Fixture::new();
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    f.trusted("shop").set_allowed_hosts(allowed.iter().map(|h| h.to_string()).collect()).unwrap();
    f.mcp_asks();
    let seen = Arc::new(Mutex::new(None));
    let kept = seen.clone();
    let ctx = SendContext::new(
        f.ws.clone(),
        Arc::new(move |q| {
            *kept.lock().unwrap() = Some(q.clone());
            false
        }),
    );
    let outcome = send(&ctx, &doc, Some("shop"), Some("dev"), Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Denied { .. }), "{outcome:?}");
    seen.lock().unwrap().take().unwrap()
}

fn get(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), ..Default::default() }
}

fn visible(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

#[test]
fn the_destination_is_the_resolved_one() {
    let q = asked(vec![visible("base_url", "https://api.example.com@evil.test/v1")], &[], get("{{base_url}}/users?page=2"));
    assert_eq!((q.details.destination.as_str(), q.details.host_is_secret), ("https://evil.test:443", false));
    assert_eq!(q.details.path, "/v1/users?page=2");
    let q = asked(vec![], &[], get("http://EXAMPLE.test:8080"));
    assert_eq!((q.details.destination.as_str(), q.details.path.as_str()), ("http://example.test:8080", "/"));
}

#[test]
fn a_secret_host_is_named_and_a_secret_address_shows_its_host() {
    let q = asked(vec![EnvVar::new("Host", "Internal-Box.test")], &["http://internal-box.test"], get("http://{{Host}}/x"));
    assert_eq!((q.details.destination.as_str(), q.details.host_is_secret), ("http://{{Host}}:80", true));
    let q = asked(vec![EnvVar::new("pin", "7q3")], &["http://*.x.test"], get("http://{{pin}}.x.test/"));
    assert_eq!((q.details.destination.as_str(), q.details.host_is_secret), ("http://{{pin}}.x.test:80", true));
    let q = asked(vec![EnvVar::new("base_url", "https://api.example.com/v2")], &["api.example.com"], get("{{base_url}}/x"));
    assert_eq!((q.details.destination.as_str(), q.details.host_is_secret), ("https://api.example.com:443", false));
    assert!(!format!("{q:?}").contains("/v2"), "{q:?}");
}

#[test]
fn secrets_headers_and_size_are_listed_without_values() {
    let doc = RequestDoc {
        method: "POST".into(),
        headers: vec![KeyValue::new("X-Key", "{{token}}"), KeyValue::new("X-Pin", "{{pin}}")],
        body: RequestBody::Raw { content_type: "text/plain".into(), text: "0123456789".into() },
        ..get("http://a.test/{{token}}")
    };
    let q = asked(vec![EnvVar::new("token", "s3cr3t-value"), EnvVar::new("pin", "7q3"), EnvVar::new("unused", "not-in-there")], &["http://a.test"], doc);
    assert_eq!(q.details.secrets, ["token", "pin"]);
    assert_eq!(q.details.header_names, ["X-Key", "X-Pin", "Content-Type"]);
    assert_eq!((q.method.as_str(), q.details.path.as_str(), q.details.body_bytes), ("POST", "/{{token}}", 10));
    let shown = format!("{q:?}");
    assert!(!shown.contains("s3cr3t") && !shown.contains("7q3"), "{shown}");
}
