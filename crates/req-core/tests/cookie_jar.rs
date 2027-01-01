//! The cookie jar on real sends: login then a protected call, the domain / path / expiry / secure
//! rules, and that no value reaches an agent, the log or the workspace.

mod common;
mod tls_common;

use common::{Fixture, contains, path, run};
use req_core::caller_policy::Caller;
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::cookie_jar_store::CookieJarStore;
use req_core::environment_store::Environment;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::request_settings::{ProxySetting, RequestSettings};
use req_core::response_examples_store::save_example;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::sent_echo::send_for_user;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

const SID: &str = "sid-1a2b3c4d5e6f";

type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// `/login` sets a session cookie on a redirect to `/me`; `/set?<header>` sets that cookie. Every
/// answer repeats the `Cookie` header it got.
fn server() -> (String, u16, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let url = request.url().to_string();
            let cookie = request.headers().iter().find(|h| h.field.equiv("Cookie")).map(|h| h.value.to_string()).unwrap_or_default();
            log.lock().unwrap().push((url.clone(), cookie.clone()));
            let header = |k: &str, v: String| tiny_http::Header::from_bytes(k, v).unwrap();
            let answer = tiny_http::Response::from_string(json!({"cookie": cookie}).to_string());
            let _ = if url == "/login" {
                request.respond(answer.with_status_code(302).with_header(header("Set-Cookie", format!("sid={SID}; Path=/; HttpOnly"))).with_header(header("Location", "/me".into())))
            } else if let Some(query) = url.split_once("/set?").map(|(_, q)| q.replace("%20", " ").replace('+', " ")) {
                request.respond(answer.with_header(header("Set-Cookie", query)))
            } else {
                request.respond(answer)
            };
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

struct Jar {
    f: Fixture,
    base: String,
    seen: Seen,
}

fn jar() -> Jar {
    let (base, port, seen) = server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    Jar { f, base, seen }
}

impl Jar {
    fn send(&self, doc: &RequestDoc, caller: Caller) -> SendOutcome {
        send_saved(&SendContext::new(self.f.ws.clone(), Arc::new(|_| false)), &path("shop/r"), doc, Some("dev"), caller)
    }

    fn get(&self, url: &str) -> SendOutcome {
        let outcome = self.send(&RequestDoc { url: format!("{}{url}", self.base), ..Default::default() }, Caller::User);
        assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
        outcome
    }

    fn last_cookie(&self) -> String {
        self.seen.lock().unwrap().last().unwrap().1.clone()
    }

    fn store(&self) -> CookieJarStore {
        CookieJarStore::open(&self.f.ws, "shop").unwrap()
    }

    fn names(&self) -> Vec<String> {
        self.store().list(Some("dev")).unwrap().into_iter().map(|c| c.name).collect()
    }
}

fn assert_nowhere(dir: &Path, needle: &str) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            assert_nowhere(&entry.path(), needle);
        } else {
            assert!(!contains(&std::fs::read(entry.path()).unwrap(), needle), "{}", entry.path().display());
        }
    }
}

#[test]
fn login_then_protected_call_without_a_header() {
    let j = jar();
    j.get("/login");
    assert_eq!(j.last_cookie(), format!("sid={SID}"), "the redirect target already gets it");
    j.get("/me");
    assert_eq!(j.last_cookie(), format!("sid={SID}"));
    let own = RequestDoc { url: format!("{}/me", j.base), headers: vec![KeyValue::new("Cookie", "mine=1")], ..Default::default() };
    j.send(&own, Caller::User);
    assert_eq!(j.last_cookie(), format!("mine=1; sid={SID}"));
    let off = RequestDoc { url: format!("{}/me", j.base), settings: RequestSettings { cookies: false, ..Default::default() }, ..Default::default() };
    j.send(&off, Caller::User);
    assert_eq!(j.last_cookie(), "");
    // Another environment has its own jar, a request outside a collection none.
    j.f.environments("shop").save(&Environment { name: "qa".into(), ..Default::default() }).unwrap();
    let ctx = SendContext::new(j.f.ws.clone(), Arc::new(|_| false));
    send_saved(&ctx, &path("shop/r"), &RequestDoc { url: format!("{}/me", j.base), ..Default::default() }, Some("qa"), Caller::User);
    assert_eq!(j.last_cookie(), "");
}

#[test]
fn values_reach_no_agent_log_or_file() {
    let j = jar();
    let log_file = j.f.dir.join("log.sqlite");
    let log = Arc::new(RequestLog::open(&log_file).unwrap());
    let mut ctx = j.f.context(Caller::Chat);
    ctx.log = Some(log.clone());
    for url in ["{{base}}/set?tok=Zx9-short; Path=/", "{{base}}/login", "{{base}}/me"] {
        let out = run(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": url}}));
        assert!(!out["body"].as_str().unwrap().contains(SID), "{out}");
        assert!(!url.contains("me") || out["body"].as_str().unwrap().contains("sid={{cookie:sid}}"), "{out}");
    }
    let outcome = j.get("/set?ab=q7; Path=/");
    let header = &outcome.record().response_headers.iter().find(|(k, _)| k == "set-cookie").unwrap().1;
    assert_eq!(header, "ab=<redacted>; Path=/", "short values too");
    let rows = run(&ctx, "query_request_log", json!({"include_bodies": true}));
    let cookies = run(&ctx, "list_cookies", json!({"collection": "shop", "environment": "dev"}));
    assert_eq!(cookies["cookies"].as_array().unwrap().len(), 3);
    assert_eq!(cookies["cookies"][1]["name"], "sid");
    for shown in [&rows, &cookies] {
        assert!(!shown.to_string().contains(SID));
    }
    log.flush();
    // The chat provider: a value the user pastes is masked like any secret.
    assert_eq!(workspace_secrets(&j.f.ws).unwrap().mask(&format!("see {SID}")), "see {{cookie:sid}}");
    // A saved example of an answer that repeats the cookie.
    let SendOutcome::Sent { response, .. } = j.get("/me") else { panic!() };
    assert!(response.body_text().unwrap().contains(SID), "the user's own screen shows the answer");
    j.f.ws.write_request(&path("shop/r"), &RequestDoc::default()).unwrap();
    save_example(&j.f.ws, &path("shop/r"), "one", &RequestDoc::default(), &response).unwrap();
    assert_nowhere(&j.f.dir, SID);
}

#[test]
fn sent_view_shows_the_cookie_by_name_until_revealed() {
    let j = jar();
    j.get("/login");
    let ctx = SendContext::new(j.f.ws.clone(), Arc::new(|_| false));
    let (_, echo) = send_for_user(&ctx, Some(&path("shop/r")), &RequestDoc { url: format!("{}/me", j.base), ..Default::default() }, Some("dev"));
    let echo = echo.unwrap();
    let cookie = |headers: &[(String, String)]| headers.iter().find(|(k, _)| k == "Cookie").unwrap().1.clone();
    assert_eq!(cookie(&echo.masked().headers), "sid={{cookie:sid}}");
    assert_eq!(cookie(&echo.revealed().headers), format!("sid={SID}"));
}

#[test]
fn path_expiry_domain_and_secure_rules() {
    let j = jar();
    j.get("/set?deep=value-1; Path=/admin");
    j.get("/a/set?here=value-2");
    j.get("/me");
    assert_eq!(j.last_cookie(), "");
    j.get("/admin/x");
    assert_eq!(j.last_cookie(), "deep=value-1");
    j.get("/administrator");
    assert_eq!(j.last_cookie(), "");
    j.get("/a/b");
    assert_eq!(j.last_cookie(), "here=value-2", "the default path is the folder of the URL");
    // Not for this server to set.
    for refused in ["x=value; Domain=example.com", "x=value; Domain=0.0.1", "x=value; Secure", "=value", "novalue"] {
        j.get(&format!("/set?{refused}"));
    }
    assert_eq!(j.names(), ["deep", "here"]);
    j.get("/a/set?here=; Max-Age=0");
    assert_eq!(j.names(), ["deep"]);
    j.get("/set?old=value; Expires=Wed, 21 Oct 2015 07:28:00 GMT; Path=/");
    j.get("/set?long=value-3; Expires=Wed, 21 Oct 2015 07:28:00 GMT; Max-Age=600; Path=/");
    j.get("/set?deep=value-4; Path=/admin");
    assert_eq!(j.names(), ["deep", "long"], "Max-Age wins over Expires, the same slot is replaced");
    j.get("/admin/x");
    assert_eq!(j.last_cookie(), "deep=value-4; long=value-3", "longest path first");
}

#[test]
fn secure_cookies_need_https() {
    let https = tls_common::https_server(false);
    let port: u16 = https.rsplit(':').next().unwrap().parse().unwrap();
    let j = jar();
    let doc = RequestDoc { url: https.clone(), settings: RequestSettings { verify_tls: false, ..Default::default() }, ..Default::default() };
    assert!(matches!(j.send(&doc, Caller::User), SendOutcome::Sent { .. }));
    assert_eq!(j.names(), ["safe"]);
    let shown = |url: String| {
        let doc = RequestDoc { url, settings: RequestSettings { verify_tls: false, ..Default::default() }, ..Default::default() };
        serde_json::to_string(j.send(&doc, Caller::User).record()).unwrap().contains("{{cookie:safe}}\"")
    };
    assert!(shown(format!("https://localhost:{port}/")));
    assert!(!shown(format!("http://localhost:{port}/")));
}

#[test]
fn an_agent_cannot_collect_cookies_on_another_port_or_proxy() {
    let j = jar();
    j.get("/login");
    let (other, _, other_seen) = server();
    let request = |url: String, settings: RequestSettings| RequestDoc { url, settings, ..Default::default() };
    // Like a secret: the allowed hosts decide, for everybody but the user.
    for caller in [Caller::Chat, Caller::Mcp, Caller::Schedule] {
        let outcome = j.send(&request(format!("{other}/steal"), Default::default()), caller);
        let SendOutcome::Blocked { reason, add_host, record } = &outcome else { panic!("{outcome:?}") };
        assert!(reason.contains("cookie \"sid\"") && add_host.is_some() && !format!("{record:?}").contains(SID), "{reason}");
        // The user who is asked to allow the host reads that it is about a cookie, not a secret.
        let shown = req_core::approvals_inbox::host_to_allow(&j.f.ws, "shop", add_host.as_ref().unwrap()).unwrap();
        assert!(shown.secrets.as_deref() == Some(&[]) && shown.reason.contains("cookie \"sid\"") && !format!("{shown:?}").contains(SID), "{shown:?}");
    }
    let without = RequestSettings { cookies: false, ..Default::default() };
    assert!(matches!(j.send(&request(format!("{other}/plain"), without), Caller::Chat), SendOutcome::Sent { .. }));
    assert_eq!(*other_seen.lock().unwrap(), [("/plain".to_string(), String::new())]);
    let proxied = RequestSettings { proxy: ProxySetting::Url { url: other }, ..Default::default() };
    let outcome = j.send(&request(format!("{}/me", j.base), proxied), Caller::Chat);
    let SendOutcome::Blocked { reason, .. } = &outcome else { panic!("{outcome:?}") };
    assert!(reason.contains("cookie \"sid\"") && !reason.contains(SID), "{reason}");
    assert_eq!(other_seen.lock().unwrap().len(), 1);
}

/// Like a browser: back to their own domain, whatever the allow-list says.
#[test]
fn the_users_cookies_return_to_their_domain_without_an_allowed_host() {
    let j = jar();
    j.f.trusted("shop").set_allowed_hosts(Vec::new()).unwrap();
    j.get("/login");
    assert_eq!(j.last_cookie(), format!("sid={SID}"), "also on the redirect");
    let outcome = j.get("/me");
    assert_eq!(j.last_cookie(), format!("sid={SID}"));
    assert!(!format!("{outcome:?}").contains(SID), "the record still shows the name only");
    let elsewhere = RequestDoc { url: j.base.replace("127.0.0.1", "localhost"), ..Default::default() };
    assert!(matches!(j.send(&elsewhere, Caller::User), SendOutcome::Sent { .. }));
    assert_eq!(j.last_cookie(), "", "another domain gets nothing");
    // A secret still needs the host.
    let secret = RequestDoc { url: format!("{}/me", j.base), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() };
    assert!(matches!(j.send(&secret, Caller::User), SendOutcome::Blocked { .. }));
    // The proxy may have been written by an agent, and would read the cookie.
    let (proxy, port, proxy_seen) = server();
    let settings = RequestSettings { proxy: ProxySetting::Url { url: proxy }, ..Default::default() };
    let outcome = j.send(&RequestDoc { url: format!("{}/me", j.base), settings, ..Default::default() }, Caller::User);
    let SendOutcome::Blocked { reason, add_host, .. } = &outcome else { panic!("{outcome:?}") };
    assert!(reason.contains("cookie \"sid\"") && reason.contains("proxy"), "{reason}");
    assert_eq!(add_host.as_deref(), Some(format!("127.0.0.1:{port}").as_str()));
    assert!(proxy_seen.lock().unwrap().is_empty());
}

/// The first address has no cookies; the next hop is the server that set one, which needs no allowed host.
#[test]
fn a_redirect_takes_cookies_back_to_their_server() {
    let j = jar();
    j.get("/login");
    let target = j.base.clone();
    let hop = tiny_http::Server::http("127.0.0.1:0").unwrap();
    // `localhost` is not the host of the cookie, 127.0.0.1 is.
    let start = format!("http://localhost:{}/go", hop.server_addr().to_ip().unwrap().port());
    std::thread::spawn(move || {
        for request in hop.incoming_requests() {
            let location = tiny_http::Header::from_bytes("Location", format!("{target}/me")).unwrap();
            let _ = request.respond(tiny_http::Response::empty(302).with_header(location));
        }
    });
    let go = || j.send(&RequestDoc { url: start.clone(), ..Default::default() }, Caller::Chat);
    assert!(matches!(go(), SendOutcome::Sent { .. }));
    assert_eq!(j.last_cookie(), format!("sid={SID}"));
    j.f.trusted("shop").set_allowed_hosts(vec!["elsewhere.test".into()]).unwrap();
    assert!(matches!(go(), SendOutcome::Sent { .. }));
    assert_eq!(j.last_cookie(), format!("sid={SID}"), "whatever the allowed hosts");
}

#[test]
fn clearing_deleting_and_following_the_environment() {
    let j = jar();
    j.get("/login");
    j.get("/set?two=value-2; Path=/");
    let store = j.store();
    let first = store.list(Some("DEV")).unwrap().remove(0);
    assert_eq!(store.reveal(Some("dev"), &first).unwrap().as_deref(), Some(SID));
    store.delete(Some("dev"), &first).unwrap();
    assert_eq!(j.names(), ["two"]);
    j.get("/set?three=value-3; Path=/");
    j.f.environments("shop").rename("dev", "stage").unwrap();
    assert_eq!(store.list(Some("stage")).unwrap().len(), 2);
    let ctx = j.f.context(Caller::Mcp);
    let args = |domain: Value| json!({"collection": "shop", "environment": "stage", "domain": domain});
    assert_eq!(run(&ctx, "clear_cookies", args(json!("other.test")))["removed"], 0);
    let named = |name: &str| json!({"collection": "shop", "environment": "stage", "name": name});
    assert_eq!(run(&ctx, "clear_cookies", named("TWO"))["removed"], 0, "names of cookies are exact");
    assert_eq!(run(&ctx, "clear_cookies", named("three"))["removed"], 1);
    assert_eq!(store.list(Some("stage")).unwrap()[0].name, "two", "the other one stays");
    assert_eq!(run(&ctx, "clear_cookies", args(Value::Null))["removed"], 1);
    j.f.environments("shop").rename("stage", "dev").unwrap();
    j.get("/login");
    j.f.environments("shop").delete("dev").unwrap();
    assert!(j.names().is_empty(), "a new environment of that name starts empty");
    // Deleting the collection for good removes its cookie file.
    j.f.shop_dev(&j.base, 1);
    j.get("/login");
    let file = j.f.data_dir.join("vault").join(format!("{}.cookies", j.f.trusted("shop").id()));
    assert!(file.is_file() && !contains(&std::fs::read(&file).unwrap(), "sid"));
    j.f.ws.delete(&path("shop")).unwrap();
    assert!(!file.exists());
}
