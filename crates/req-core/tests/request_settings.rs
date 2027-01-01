//! The per-request settings, each against a real local server: timeout, redirects, TLS, proxy,
//! HTTP version, URL encoding.

mod common;
mod tls_common;

use common::{Fixture, TOKEN, echo_server, path, run, run_error};
use req_core::caller_policy::Caller;
use req_core::environment_store::VarMap;
use req_core::http_request_sender::{ResponseData, resolve_request, send_request};
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::request_settings::{HttpVersion, ProxySetting, RequestSettings};
use req_core::send_gateway::{SendContext, SendOutcome, send};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tls_common::https_server;

fn doc(url: impl Into<String>, settings: RequestSettings) -> RequestDoc {
    RequestDoc { url: url.into(), settings, ..Default::default() }
}

fn try_get(doc: &RequestDoc) -> Result<ResponseData, String> {
    send_request(&resolve_request(doc, &VarMap::new()).unwrap(), Duration::from_secs(10)).map_err(|e| e.to_string())
}

/// `/hop/<n>` redirects n times; `/post/<status>` redirects once; everything else is echoed.
fn redirecting_server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let url = request.url().to_string();
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let to = |status: u16, target: String| tiny_http::Response::empty(status).with_header(tiny_http::Header::from_bytes("Location", target).unwrap());
            let _ = if let Some(left) = url.strip_prefix("/hop/").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n > 0) {
                request.respond(to(302, format!("/hop/{}", left - 1)))
            } else if let Some(status) = url.strip_prefix("/post/").and_then(|s| s.parse().ok()) {
                request.respond(to(status, "/landed".into()))
            } else {
                let headers: String = request.headers().iter().map(|h| format!("{}: {}\n", h.field.to_string().to_lowercase(), h.value)).collect();
                let echo = format!("{} {url}\n{headers}\n{body}", request.method());
                request.respond(tiny_http::Response::from_string(echo))
            };
        }
    });
    base
}

#[test]
fn redirects_can_be_limited_or_switched_off() {
    let base = redirecting_server();
    let url = format!("{base}/hop/3");
    assert_eq!(try_get(&doc(&url, RequestSettings::default())).unwrap().redirects.len(), 3);
    assert_eq!(try_get(&doc(&url, RequestSettings { max_redirects: 3, ..Default::default() })).unwrap().status, 200);
    let error = try_get(&doc(&url, RequestSettings { max_redirects: 2, ..Default::default() })).unwrap_err();
    assert!(error.contains("too many redirects (over 2)"), "{error}");
    let stopped = try_get(&doc(&url, RequestSettings { follow_redirects: false, ..Default::default() })).unwrap();
    assert_eq!((stopped.status, stopped.redirects.len(), stopped.final_url), (302, 0, url));
}

#[test]
fn redirected_posts_follow_the_browser_rules() {
    let base = redirecting_server();
    for (status, method, keeps) in [(301, "GET", false), (302, "GET", false), (303, "GET", false), (307, "POST", true), (308, "POST", true)] {
        let mut request = doc(format!("{base}/post/{status}"), RequestSettings::default());
        request.method = "POST".into();
        request.auth = AuthConfig::Bearer { token: "same-host".into() };
        request.body = RequestBody::Raw { content_type: "text/plain".into(), text: "payload".into() };
        let echo = try_get(&request).unwrap().body_text().unwrap();
        assert!(echo.starts_with(&format!("{method} /landed\n")), "{status}: {echo}");
        assert_eq!((echo.contains("payload"), echo.contains("content-type: text/plain")), (keeps, keeps), "{status}");
        assert!(echo.contains("authorization: Bearer same-host") && echo.contains(&format!("referer: {base}/post/{status}")), "{echo}");
    }
}

#[test]
fn credentials_stay_with_the_first_server() {
    let (second, _, seen) = echo_server();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        let request = server.recv().unwrap();
        let _ = request.respond(tiny_http::Response::empty(302).with_header(tiny_http::Header::from_bytes("Location", second).unwrap()));
    });
    let mut request = doc(base, RequestSettings::default());
    request.auth = AuthConfig::Bearer { token: "mine".into() };
    request.headers = vec![KeyValue::new("Cookie", "own=1"), KeyValue::new("X-Other", "kept")];
    try_get(&request).unwrap();
    let got = seen.lock().unwrap()[0].to_lowercase();
    assert!(!got.contains("mine") && !got.contains("own=1") && got.contains("x-other: kept"), "{got}");
}

#[test]
fn timeout_of_the_request_wins_over_the_callers() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let f = Fixture::new();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    let outcome = send(&ctx, &doc(url, RequestSettings { timeout_seconds: Some(1), ..Default::default() }), None, None, Caller::User);
    let SendOutcome::Failed { error, record, .. } = outcome else { panic!() };
    assert_eq!(error, "Timed out (1 seconds)");
    // Logged as 0 ms, a time-out would make the percentiles better.
    assert!(record.duration_ms >= 1_000, "{} ms", record.duration_ms);
}

#[test]
fn unverified_tls_is_a_choice_and_is_marked() {
    let base = https_server(false);
    let error = try_get(&doc(&base, RequestSettings::default())).unwrap_err();
    assert!(error.to_lowercase().contains("certificate"), "{error}");
    let response = try_get(&doc(&base, RequestSettings { verify_tls: false, ..Default::default() })).unwrap();
    assert_eq!((response.body_text().as_deref(), response.tls_unverified), (Some("hello"), true));
    let (plain, ..) = echo_server();
    assert!(!try_get(&doc(plain, RequestSettings { verify_tls: false, ..Default::default() })).unwrap().tls_unverified, "http has no certificate");

    let f = Fixture::new();
    let ctx = f.context(Caller::Chat);
    let off = json!({"url": base, "settings": {"verify_tls": false}});
    assert!(run_error(&ctx, "save_request", json!({"path": "shop/r", "request": off})).contains("only the user"));
    assert!(run_error(&ctx, "send_request", json!({"request": off})).contains("only the user"));
    // What the user switched off stays off when an agent edits something else.
    f.ws.write_request(&path("shop/r"), &doc(&base, RequestSettings { verify_tls: false, ..Default::default() })).unwrap();
    run(&ctx, "save_request", json!({"path": "shop/r", "request": {"docs": "x"}}));
    assert!(!f.ws.read_request(&path("shop/r")).unwrap().settings.verify_tls);
}

/// `-k` of a command an agent imports counts for nothing; the user's own paste still honours it.
#[test]
fn no_tool_turns_certificate_checks_off_or_names_a_proxy_or_certificate() {
    let f = Fixture::new();
    for caller in [Caller::Chat, Caller::Mcp] {
        let ctx = f.context(caller);
        for (n, flag) in ["-k", "--insecure", "-skL"].into_iter().enumerate() {
            let item = format!("shop/{caller:?}{n}");
            let answer = run(&ctx, "import_curl", json!({"path": item, "curl": format!("curl {flag} https://a.test/x")}));
            assert_eq!(answer["note"], "ignored: -k (only you can turn off certificate checks)");
            assert!(f.ws.read_request(&path(&item)).unwrap().settings.verify_tls, "{flag}");
        }
        assert!(run(&ctx, "import_curl", json!({"path": "shop/plain", "curl": "curl -x http://p.test:1 https://a.test/x"})).get("note").is_none());
        assert_eq!(f.ws.read_request(&path("shop/plain")).unwrap().settings, RequestSettings::default());

        let proxy = |url: &str| json!({"url": "http://a.test", "settings": {"proxy": {"mode": "url", "url": url}}});
        assert!(run_error(&ctx, "save_request", json!({"path": "shop/p", "request": proxy("http://p.test:1")})).contains("only the user can name a proxy"));
        assert!(run_error(&ctx, "send_request", json!({"request": proxy("http://p.test:1")})).contains("only the user can name a proxy"));
        // The proxy the user chose stays, but cannot be exchanged.
        let own = RequestSettings { proxy: ProxySetting::Url { url: "http://mine.test:1".into() }, ..Default::default() };
        f.ws.write_request(&path("shop/own"), &doc("http://a.test", own.clone())).unwrap();
        run(&ctx, "save_request", json!({"path": "shop/own", "request": {"docs": "x"}}));
        assert_eq!(f.ws.read_request(&path("shop/own")).unwrap().settings, own);
        assert!(run_error(&ctx, "save_request", json!({"path": "shop/own", "request": proxy("http://p.test:1")})).contains("only the user"));

        // No such field reaches a file.
        run(&ctx, "save_request", json!({"path": "shop/c", "request": {"url": "https://a.test", "settings": {"client_certificate": "a.test", "allow_agents": true}}}));
        assert!(!f.file("shop/c.req.json").contains("certificate") && !f.file("shop/c.req.json").contains("allow_agents"));
        for field in ["verify_tls", "settings", "proxy", "client_certificate"] {
            assert!(run_error(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {field: false}})).contains("invalid field"), "{field}");
        }
    }
}

#[test]
fn http_version_and_raw_query() {
    let (base, ..) = echo_server();
    let mut request = doc(&base, RequestSettings { http_version: HttpVersion::Http11, encode_url: false, ..Default::default() });
    request.params = vec![KeyValue::new("q", "a%20b"), KeyValue::new("list", "1,2")];
    let response = try_get(&request).unwrap();
    assert_eq!(response.http_version, "HTTP/1.1");
    assert!(response.body_text().unwrap().starts_with("/?q=a%20b&list=1,2\n"));
    // An http/1.1 server cannot answer http/2: the setting is really applied.
    assert!(try_get(&doc(&base, RequestSettings { http_version: HttpVersion::Http2, ..Default::default() })).is_err());
}

#[test]
fn a_proxy_gets_the_request_but_no_secret_unless_trusted() {
    // A proxy sees the absolute URL; answering it is enough to show where the request went.
    let (proxy, proxy_port, seen) = echo_server();
    let through = |url: String| RequestSettings { proxy: ProxySetting::Url { url }, ..Default::default() };
    let response = try_get(&doc("http://api.test/x", through(proxy.clone()))).unwrap();
    assert!(response.body_text().unwrap().starts_with("http://api.test/x"));
    for bad in ["socks5://127.0.0.1:1", "not a url", ""] {
        assert!(try_get(&doc("http://api.test/x", through(bad.into()))).unwrap_err().contains("proxy"), "{bad}");
    }

    let f = Fixture::new();
    f.shop_dev("http://api.test", 80);
    f.trusted("shop").set_allowed_hosts(vec!["http://api.test".into()]).unwrap();
    let ctx = f.context(Caller::Chat);
    let request = json!({"url": "{{base}}/x", "auth": {"type": "bearer", "token": "{{token}}"}, "settings": {"proxy": {"mode": "url", "url": proxy}}});
    f.ws.write_request(&path("shop/x"), &serde_json::from_value(request).unwrap()).unwrap();
    let args = json!({"path": "shop/x", "environment": "dev"});
    let error = run_error(&ctx, "send_request", args.clone());
    assert!(error.contains("Blocked: secret \"token\""), "{error}");
    assert_eq!(seen.lock().unwrap().len(), 1);
    f.trusted("shop").set_allowed_hosts(vec!["http://api.test".into(), format!("127.0.0.1:{proxy_port}")]).unwrap();
    assert!(!run(&ctx, "send_request", args).to_string().contains(TOKEN));
    assert!(seen.lock().unwrap()[1].contains(TOKEN));
}
