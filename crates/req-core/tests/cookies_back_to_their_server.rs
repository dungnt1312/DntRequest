//! A cookie a server set goes back to that server although it is no allowed host, also for agents and schedules; to
//! nobody else, not unread by a proxy or an unchecked server, and never into an answer.

mod common;
mod tls_common;

use common::{Fixture, TOKEN, path, run, run_error};
use req_core::caller_policy::Caller;
use req_core::cookie_jar_store::CookieJarStore;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::request_settings::{ProxySetting, RequestSettings};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::windows_dpapi_secret::{protect, unprotect};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const SID: &str = "sid-0a1b2c3d4e5f6071";

type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// Sets `sid` with every answer and repeats the `Cookie` header it got; `/to?<url>` leads there.
fn server() -> (String, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
    let seen = Seen::default();
    let kept = seen.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let url = request.url().to_string();
            let cookie = request.headers().iter().find(|h| h.field.equiv("Cookie")).map(|h| h.value.to_string()).unwrap_or_default();
            kept.lock().unwrap().push((url.clone(), cookie.clone()));
            let header = |name: &str, value: &str| tiny_http::Header::from_bytes(name, value).unwrap();
            let answer = tiny_http::Response::from_string(json!({"cookie": cookie}).to_string()).with_header(header("Set-Cookie", &format!("sid={SID}; Path=/; HttpOnly")));
            let _ = match url.strip_prefix("/to?") {
                Some(to) => request.respond(answer.with_status_code(302).with_header(header("Location", to))),
                None => request.respond(answer),
            };
        }
    });
    (base, seen)
}

/// `dev` of `shop` with the secret `token`, and no allowed host.
fn shop(base: &str) -> Fixture {
    let f = Fixture::new();
    f.shop_dev(base, 1);
    f.trusted("shop").set_allowed_hosts(Vec::new()).unwrap();
    f
}

fn get(url: impl Into<String>) -> RequestDoc {
    RequestDoc { url: url.into(), ..Default::default() }
}

fn send(f: &Fixture, doc: &RequestDoc, caller: Caller) -> SendOutcome {
    send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| false)), &path("shop/r"), doc, Some("dev"), caller)
}

fn assert_blocked(outcome: &SendOutcome, cargo: &str) {
    let SendOutcome::Blocked { reason, record, .. } = outcome else { panic!("{outcome:?}") };
    assert!(reason.contains(cargo) && !reason.contains(SID) && !format!("{record:?}").contains(SID), "{reason}");
}

fn last(seen: &Seen) -> String {
    seen.lock().unwrap().last().unwrap().1.clone()
}

#[test]
fn an_agent_sends_again_to_a_server_that_set_a_cookie() {
    let (base, seen) = server();
    let f = shop(&base);
    let ctx = f.context(Caller::Mcp);
    for at in 0..3 {
        let out = run(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": "{{base}}/get"}}));
        assert_eq!(last(&seen), if at == 0 { String::new() } else { format!("sid={SID}") });
        assert!(out["status"] == 200 && !out.to_string().contains(SID), "{out}");
        assert_eq!(out["body"].as_str().unwrap().contains("{{cookie:sid}}"), at > 0, "{out}");
    }
    assert!(!run(&ctx, "list_cookies", json!({"collection": "shop", "environment": "dev"})).to_string().contains(SID));
    for name in ["one", "two"] {
        f.ws.write_request(&path(&format!("shop/flow/{name}")), &get("{{base}}/get")).unwrap();
    }
    let sent = seen.lock().unwrap().len();
    let report = run(&ctx, "run_collection", json!({"path": "shop/flow", "environment": "dev"}));
    assert!(report["success"] == true && !report.to_string().contains(SID), "{report}");
    assert!(seen.lock().unwrap()[sent..].iter().all(|(_, cookie)| *cookie == format!("sid={SID}")));
    assert!(matches!(send(&f, &get("{{base}}/get"), Caller::Schedule), SendOutcome::Sent { .. }));
}

#[test]
fn no_other_host_port_or_front_server_gets_it() {
    let (base, _) = server();
    let (other, other_seen) = server();
    let f = shop(&base);
    assert!(matches!(send(&f, &get("{{base}}/get"), Caller::Mcp), SendOutcome::Sent { .. }));
    // Another program on this computer: the same host for a cookie jar, but not who set it.
    assert_blocked(&send(&f, &get(format!("{other}/steal")), Caller::Mcp), "cookie \"sid\"");
    let elsewhere = send(&f, &get(format!("{}/x", other.replace("127.0.0.1", "localhost"))), Caller::Mcp);
    assert!(matches!(elsewhere, SendOutcome::Sent { .. }), "{elsewhere:?}");
    assert_eq!(last(&other_seen), "", "another domain gets nothing");
    // A shared front server would hand it to the site named there.
    let fronted = RequestDoc { headers: vec![KeyValue::new("Host", "elsewhere.test")], ..get("{{base}}/get") };
    assert_blocked(&send(&f, &fronted, Caller::Mcp), "cookie \"sid\"");
    let proxied = RequestDoc { settings: RequestSettings { proxy: ProxySetting::Url { url: other.clone() }, ..Default::default() }, ..get("{{base}}/get") };
    assert_blocked(&send(&f, &proxied, Caller::Mcp), "cookie \"sid\"");
    assert_eq!(other_seen.lock().unwrap().len(), 1);
}

#[test]
fn a_redirect_takes_it_to_its_own_server_only() {
    let (base, seen) = server();
    let (other, other_seen) = server();
    let f = shop(&base);
    assert!(matches!(send(&f, &get("{{base}}/get"), Caller::Mcp), SendOutcome::Sent { .. }));
    // `other` as `localhost`: a host of its own, that sets a cookie of its own.
    let other_host = other.replace("127.0.0.1", "localhost");
    assert!(matches!(send(&f, &get(format!("{other_host}/to?{base}/back")), Caller::Mcp), SendOutcome::Sent { .. }));
    assert_eq!(seen.lock().unwrap().last().unwrap(), &("/back".to_string(), format!("sid={SID}")));
    CookieJarStore::open(&f.ws, "shop").unwrap().clear(Some("dev"), Some("localhost")).unwrap();
    for to in [format!("{other_host}/a"), format!("{other}/b")] {
        assert!(matches!(send(&f, &get(format!("{base}/to?{to}")), Caller::Mcp), SendOutcome::Sent { .. }));
        assert_eq!(last(&other_seen), "", "{to}");
    }
}

#[test]
fn it_needs_a_checked_certificate_and_does_not_leave_tls() {
    let https = tls_common::https_server(false);
    let f = shop(&https);
    let unchecked = RequestDoc { settings: RequestSettings { verify_tls: false, ..Default::default() }, ..get(https) };
    assert!(matches!(send(&f, &unchecked, Caller::User), SendOutcome::Sent { .. }));
    let outcome = send(&f, &unchecked, Caller::Mcp);
    assert!(matches!(&outcome, SendOutcome::Denied { reason, .. } if reason.contains("does not check the server's certificate")), "{outcome:?}");
}

/// Nobody noted who set a cookie of an older version, and what the user wrote into a header was set by no server.
#[test]
fn a_cookie_without_a_known_server_needs_an_allowed_host() {
    let (base, seen) = server();
    let f = shop(&base);
    assert!(matches!(send(&f, &get("{{base}}/get"), Caller::User), SendOutcome::Sent { .. }));
    let file = f.data_dir.join("vault").join(format!("{}.cookies", f.trusted("shop").id()));
    let mut jars: Value = serde_json::from_slice(&unprotect(&std::fs::read(&file).unwrap()).unwrap()).unwrap();
    let cookie = jars["environments"]["dev"][0].as_object_mut().unwrap();
    assert!(cookie.remove("set_by").is_some());
    std::fs::write(&file, protect(&serde_json::to_vec(&jars).unwrap()).unwrap()).unwrap();
    assert_blocked(&send(&f, &get("{{base}}/get"), Caller::Mcp), "cookie \"sid\"");
    // The way on for an agent: the server sets a new one.
    let ctx = f.context(Caller::Mcp);
    assert!(run_error(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": "{{base}}/get"}})).contains("cleared"));
    run(&ctx, "clear_cookies", json!({"collection": "shop", "environment": "dev"}));
    assert!((0..2).all(|_| matches!(send(&f, &get("{{base}}/get"), Caller::Mcp), SendOutcome::Sent { .. })));
    assert_eq!(last(&seen), format!("sid={SID}"));
    CookieJarStore::open(&f.ws, "shop").unwrap().clear(Some("dev"), None).unwrap();
    let written = RequestDoc { headers: vec![KeyValue::new("Cookie", "session={{token}}")], ..get("{{base}}/get") };
    let sent = seen.lock().unwrap().len();
    assert_blocked(&send(&f, &written, Caller::Mcp), "secret \"token\"");
    assert!(seen.lock().unwrap().len() == sent && !last(&seen).contains(TOKEN));
}
