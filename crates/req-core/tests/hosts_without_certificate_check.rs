//! "Agents may send secrets here without a certificate check": a mark of the user on one exact allowed host. Without it an
//! agent's request with the check off carries nothing; with it, it carries something to that host and port and no further.

mod common;
mod tls_common;

use common::{Fixture, TOKEN, path, run};
use req_core::caller_policy::Caller;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::request_settings::RequestSettings;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use rustls::{ServerConnection, StreamOwned};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use tls_common::server_config;

type Seen = Arc<Mutex<Vec<String>>>;

/// https with a certificate nobody trusts. `/to?<address>` redirects there; every request is written down.
fn server() -> (String, u16, Seen) {
    let config = server_config(false);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut tls = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), stream);
            let mut buffer = [0; 8192];
            let Ok(read) = tls.read(&mut buffer) else { continue };
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let next = request.split_whitespace().nth(1).and_then(|url| url.split_once("/to?")).map(|(_, next)| format!("Location: {next}\r\n"));
            log.lock().unwrap().push(request);
            let (status, location) = next.map_or(("200 OK", String::new()), |location| ("302 Found", location));
            let _ = tls.write_all(format!("HTTP/1.1 {status}\r\n{location}Content-Length: 0\r\nConnection: close\r\nSet-Cookie: sid=cookie-of-the-server; Path=/\r\n\r\n").as_bytes());
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    });
    (format!("https://localhost:{port}"), port, seen)
}

/// `shop` with the secret `token`; the hosts are allowed, none is marked.
fn shop(hosts: &[String]) -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://localhost", 1);
    f.trusted("shop").set_allowed_hosts(hosts.to_vec()).unwrap();
    f
}

fn unchecked(url: String, headers: &[(&str, &str)]) -> RequestDoc {
    let headers = headers.iter().map(|(key, value)| KeyValue::new(*key, *value)).collect();
    RequestDoc { url, headers, settings: RequestSettings { verify_tls: false, ..Default::default() }, ..Default::default() }
}

fn send(f: &Fixture, doc: &RequestDoc, caller: Caller) -> SendOutcome {
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    ctx.caller_detail = Some("test".into());
    send_saved(&ctx, &path("shop/x"), doc, Some("dev"), caller)
}

fn is_denied(outcome: &SendOutcome) -> bool {
    matches!(outcome, SendOutcome::Denied { reason, .. } if reason.contains("server's certificate") && reason.contains("Allowed hosts"))
}

const KEY: &[(&str, &str)] = &[("X-Key", "{{token}}")];

#[test]
fn the_mark_lets_an_agent_send_a_secret_to_exactly_that_host_and_port() {
    let ((base, port, seen), (other, other_port, other_seen)) = (server(), server());
    let (host, other_host) = (format!("localhost:{port}"), format!("localhost:{other_port}"));
    let f = shop(&[host.clone(), other_host]);
    for caller in [Caller::Chat, Caller::Mcp] {
        assert!(is_denied(&send(&f, &unchecked(format!("{base}/a"), KEY), caller)), "{caller}");
    }
    assert!(seen.lock().unwrap().is_empty());
    f.trusted("shop").set_host_without_certificate_check(&host, true).unwrap();
    for caller in [Caller::Chat, Caller::Mcp] {
        let outcome = send(&f, &unchecked(format!("{base}/a"), KEY), caller);
        assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
        assert!(seen.lock().unwrap().pop().unwrap().contains(TOKEN));
        assert!(!format!("{:?}", outcome.record()).contains(TOKEN), "masked as ever");
        assert!(is_denied(&send(&f, &unchecked(format!("{other}/a"), KEY), caller)), "{caller}: another port");
        // A front server would hand it on by this header.
        let hidden = unchecked(format!("{base}/a"), &[("X-Key", "{{token}}"), ("Host", &format!("localhost:{other_port}"))]);
        assert!(is_denied(&send(&f, &hidden, caller)), "{caller}: another host in the header");
    }
    // Only where the check is off does the mark matter.
    let checked = RequestDoc { settings: Default::default(), ..unchecked(format!("{base}/a"), KEY) };
    assert!(matches!(send(&f, &checked, Caller::Chat), SendOutcome::Failed { .. }), "the certificate is still checked by default");
    f.trusted("shop").set_host_without_certificate_check(&host, false).unwrap();
    assert!(is_denied(&send(&f, &unchecked(format!("{base}/a"), KEY), Caller::Chat)));
    assert!(other_seen.lock().unwrap().is_empty());
}

#[test]
fn a_redirect_to_another_host_or_port_is_not_followed() {
    let ((base, port, seen), (other, other_port, other_seen)) = (server(), server());
    let hosts = [format!("localhost:{port}"), format!("localhost:{other_port}")];
    let f = shop(&hosts);
    // Not even to one that has the mark as well.
    for host in &hosts {
        f.trusted("shop").set_host_without_certificate_check(host, true).unwrap();
    }
    let outcome = send(&f, &unchecked(format!("{base}/to?{other}/b"), KEY), Caller::Mcp);
    assert!(matches!(&outcome, SendOutcome::Sent { response, .. } if response.status == 302), "{outcome:?}");
    assert!(other_seen.lock().unwrap().is_empty());
    let outcome = send(&f, &unchecked(format!("{base}/to?{base}/b"), KEY), Caller::Mcp);
    assert!(matches!(&outcome, SendOutcome::Sent { response, .. } if response.status == 200), "{outcome:?}");
    assert!(seen.lock().unwrap().last().unwrap().starts_with("GET /b "));
}

/// Cookies count like secrets, also those of a later hop of a request that carries nothing itself.
#[test]
fn cookies_follow_the_same_rule() {
    let ((plain, plain_port, _), (base, port, seen)) = (server(), server());
    let f = shop(&[format!("localhost:{port}"), format!("localhost:{plain_port}")]);
    assert!(matches!(send(&f, &unchecked(format!("{base}/login"), &[]), Caller::User), SendOutcome::Sent { .. }));
    let with_cookie = || seen.lock().unwrap().iter().filter(|request| request.contains("cookie-of-the-server")).count();
    assert!(is_denied(&send(&f, &unchecked(format!("{base}/me"), &[]), Caller::Mcp)));
    // From a host that has no cookie yet.
    let from_elsewhere = unchecked(format!("{}/to?{base}/me", plain.replace("localhost", "127.0.0.1")), &[]);
    assert!(matches!(send(&f, &from_elsewhere, Caller::Mcp), SendOutcome::Sent { .. }));
    assert_eq!(with_cookie(), 0);
    f.trusted("shop").set_host_without_certificate_check(&format!("localhost:{port}"), true).unwrap();
    assert!(matches!(send(&f, &unchecked(format!("{base}/me"), &[]), Caller::Mcp), SendOutcome::Sent { .. }));
    assert_eq!(with_cookie(), 1);
}

#[test]
fn only_an_exact_allowed_host_can_have_the_mark() {
    let f = shop(&["*.example.test".into(), "api.example.test".into()]);
    let mut trusted = f.trusted("shop");
    assert!(trusted.set_host_without_certificate_check("*.example.test", true).unwrap_err().to_string().contains("exact host"));
    assert!(trusted.set_host_without_certificate_check("elsewhere.test", true).unwrap_err().to_string().contains("not an allowed host"));
    trusted.set_host_without_certificate_check("api.example.test", true).unwrap();
    assert_eq!(f.trusted("shop").hosts_without_certificate_check(), ["api.example.test"]);
    // Taken off the list and put back: the mark is gone.
    trusted.set_allowed_hosts(vec!["*.example.test".into()]).unwrap();
    trusted.set_allowed_hosts(vec!["*.example.test".into(), "api.example.test".into()]).unwrap();
    assert!(f.trusted("shop").hosts_without_certificate_check().is_empty());
}

/// Nothing in the workspace, no import and no tool sets it.
#[test]
fn no_file_and_no_tool_sets_the_mark() {
    let (base, port, seen) = server();
    let host = format!("localhost:{port}");
    let f = shop(std::slice::from_ref(&host));
    let file = f.ws.root().join("shop/collection.json");
    let mut settings: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    settings["hosts_without_certificate_check"] = json!([host]);
    settings["allowed_hosts"] = json!([host]);
    std::fs::write(&file, settings.to_string()).unwrap();
    let ctx = f.context(Caller::Mcp);
    let extra = json!({"hosts_without_certificate_check": [host], "without_certificate_check": true});
    for (tool, mut args) in [
        ("save_folder_settings", json!({"path": "shop", "settings": {"base_url": base}})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "x", "value": "y"})),
        ("save_request", json!({"path": "shop/other", "request": {"url": base}})),
        ("import_collection", json!({"text": json!({"info": {"name": "own", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}, "item": [], "hosts_without_certificate_check": [host]}).to_string()})),
    ] {
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let _ = req_core::api_tool_registry::default_registry().run(&ctx, tool, &args);
    }
    assert!(f.trusted("shop").hosts_without_certificate_check().is_empty());
    assert!(is_denied(&send(&f, &unchecked(format!("{base}/a"), KEY), Caller::Mcp)) && seen.lock().unwrap().is_empty());
    // The mark does not let an agent switch the check off either.
    f.trusted("shop").set_host_without_certificate_check(&host, true).unwrap();
    run(&ctx, "save_request", json!({"path": "shop/r", "request": {"url": base}}));
    let error = common::run_error(&ctx, "save_request", json!({"path": "shop/r", "request": {"settings": {"verify_tls": false}}}));
    assert!(error.contains("only the user can turn certificate checks off"), "{error}");
}
