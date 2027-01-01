//! Ways a secret could leave through the record of a send: the parsed URL, error texts, sizes,
//! credentials the server makes up, and the difference between a denied and an allowed send.

mod common;

use common::{Fixture, TOKEN, echo_server};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send};
use std::sync::Arc;

struct Gate {
    f: Fixture,
    ctx: SendContext,
    log: Arc<RequestLog>,
}

/// Collection `shop`, environment `dev` with these secrets and nothing allowed.
fn gate(secrets: &[(&str, &str)]) -> Gate {
    let f = Fixture::new();
    let variables = secrets.iter().map(|(k, v)| EnvVar::new(*k, *v)).collect();
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    ctx.log = Some(log.clone());
    Gate { f, ctx, log }
}

impl Gate {
    fn send(&self, doc: &RequestDoc, caller: Caller) -> SendOutcome {
        send(&self.ctx, doc, Some("shop"), Some("dev"), caller)
    }

    /// Every log row with its bodies, as JSON.
    fn logged(&self) -> String {
        self.log.flush();
        let rows = self.log.query(&LogFilter::default(), 1000, 0).unwrap();
        rows.iter().map(|r| format!("{}{:?}\n", serde_json::to_string(r).unwrap(), self.log.detail(r.id).unwrap().map(|d| (d.request_body, d.response_body, d.request_headers, d.response_headers)))).collect()
    }
}

fn get(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), ..Default::default() }
}

/// H1: the URL parser lower-cases, percent-decodes and punycodes hosts.
#[test]
fn no_part_of_a_url_shows_a_secret_in_another_spelling() {
    for (secret, traces) in [
        ("AbCdEf123456", vec!["abcdef123456"]),
        ("AbCdEf/9876Zz", vec!["abcdef", "9876zz"]),
        ("QwErTy?9876Zz", vec!["qwerty", "9876zz"]),
        ("Ab%43dEf12345", vec!["abcdef12345", "ab%43def12345"]),
        ("P\u{e4}SsWoRd77", vec!["xn--", "ssword77"]),
    ] {
        for url in ["http://{{Token}}.x.invalid/", "http://{{Token}}/", "http://a.invalid/{{Token}}/x", "http://a.invalid/?q={{Token}}", "http://u:{{Token}}@a.invalid/", "http://{{Token}}:p@a.invalid/", "http://a.invalid/#{{Token}}"] {
            for caller in [Caller::User, Caller::Chat, Caller::Schedule] {
                let g = gate(&[("Token", secret)]);
                let outcome = g.send(&get(url), caller);
                assert!(!matches!(outcome, SendOutcome::Sent { .. }), "{url}");
                let shown = format!("{}\n{}", serde_json::to_string(outcome.record()).unwrap(), g.logged());
                let lower = shown.to_lowercase();
                for trace in &traces {
                    assert!(!lower.contains(trace), "{caller} {url} shows {trace}: {shown}");
                }
            }
        }
    }
}

#[test]
fn a_literal_secret_pasted_as_host_is_masked_too() {
    let g = gate(&[("token", "AbCdEf123456")]);
    g.send(&get("http://AbCdEf123456.x.invalid/"), Caller::User);
    assert!(!g.logged().to_lowercase().contains("abcdef123456"), "{}", g.logged());
}

/// M5: values too short to search for must not come back through the resolver's errors.
#[test]
fn errors_never_quote_a_filled_in_value() {
    let g = gate(&[("pin", "7q3"), ("lines", "z9x\r\ny8w")]);
    let method = RequestDoc { method: "GE T{{pin}}".into(), ..get("http://a.invalid/") };
    let header = RequestDoc { headers: vec![KeyValue::new("X-A", "{{lines}}")], ..get("http://a.invalid/") };
    let name = RequestDoc { headers: vec![KeyValue::new("b ad{{pin}}", "1")], ..get("http://a.invalid/") };
    for doc in [get("http://a b/{{pin}}"), get("ftp://{{pin}}"), get("http://{{pin}}:99999/"), method, header, name] {
        for caller in [Caller::User, Caller::Chat] {
            let outcome = g.send(&doc, caller);
            let SendOutcome::Failed { error, .. } = &outcome else { panic!("{outcome:?}") };
            for value in ["7q3", "z9x", "y8w"] {
                assert!(!error.contains(value) && !g.logged().contains(value), "{error}");
            }
        }
    }
}

/// L1: the size of the filled-in body would tell the length of the secret.
#[test]
fn the_request_size_does_not_tell_the_length_of_a_secret() {
    let size = |secret: &str| {
        let (base, port, _) = echo_server();
        let g = gate(&[("token", secret)]);
        g.f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
        let body = RequestBody::Raw { content_type: "text/plain".into(), text: "{{token}}".into() };
        g.send(&RequestDoc { method: "POST".into(), body, ..get(&base) }, Caller::Chat).record().request_bytes
    };
    assert_eq!(size("short-one"), size("a-much-longer-secret-value-than-the-other"));
}

/// M3: a login answers with credentials the app has never seen.
#[test]
fn credentials_minted_by_the_server_are_hidden() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let mut answer = tiny_http::Response::from_string("ok");
            for (name, value) in [
                ("Set-Cookie", "sid=minted-session-1; Path=/; HttpOnly"),
                ("X-Auth-Token", "minted-token-2"),
                ("Authorization", "Bearer minted-bearer-3"),
                ("Proxy-Authenticate", "Digest realm=\"r\", nonce=\"minted-nonce-4\""),
                ("X-Request-Id", "visible-id-5"),
            ] {
                answer = answer.with_header(tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap());
            }
            let _ = request.respond(answer);
        }
    });
    let g = gate(&[("token", TOKEN)]);
    let outcome = g.send(&get(&format!("http://127.0.0.1:{port}/login")), Caller::Chat);
    let SendOutcome::Sent { response, record } = &outcome else { panic!("{outcome:?}") };
    assert!(response.headers.iter().any(|(_, v)| v.contains("minted-session-1")), "the user's screen keeps the real answer");
    let shown = format!("{:?}{}", record.response_view(), g.logged());
    assert!(!shown.contains("minted-"), "{shown}");
    for kept in ["set-cookie", "sid=", "HttpOnly", "x-auth-token", "authorization", "Digest", "visible-id-5"] {
        assert!(shown.contains(kept), "{kept}: {shown}");
    }
}

/// M1: a denied or blocked send must not tell which of many guesses is a secret.
#[test]
fn a_refused_send_does_not_mark_guesses() {
    let g = gate(&[("pin", "4821")]);
    let guesses: String = (4800..4900).map(|n| format!("{n} ")).collect();
    let doc = RequestDoc { headers: vec![KeyValue::new("X-G", &guesses)], params: vec![KeyValue::new("g", &guesses)], body: RequestBody::Raw { content_type: "text/plain".into(), text: guesses.clone() }, auth: AuthConfig::None, ..get("http://127.0.0.1:9/") };
    g.f.trusted("shop").set_environment_policy("dev", true, CallerPolicy { chat: Some(Access::Deny), ..Default::default() }).unwrap();
    let denied = g.send(&doc, Caller::Chat);
    assert!(matches!(denied, SendOutcome::Denied { .. }));
    // The same guesses with no environment named: still a secret of the collection.
    let blind = send(&g.ctx, &doc, Some("shop"), None, Caller::Chat);
    for outcome in [&denied, &blind] {
        let shown = format!("{outcome:?}{}", g.logged());
        assert!(!shown.contains("{{pin}}") && !shown.contains("\"pin\""), "{shown}");
    }
}
