//! Two panels show one project, one with dev and one with staging: what they send at the same time, and what comes
//! back, stays apart.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::capture_approvals::confirm_captures;
use req_core::cookie_jar_store::CookieJarStore;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_captures::Capture;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome};
use req_core::sent_echo::send_for_user;
use std::sync::{Arc, Barrier, Mutex};

const STAGING_TOKEN: &str = "tok-of-staging-1";

/// (URL, X-Key, Cookie) of every request.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

/// Answers a request only once the other server has one too. The answer repeats X-Key and holds a new token.
fn server(name: &'static str, both: Arc<Barrier>) -> (u16, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let header = |name: &'static str| request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.to_string()).unwrap_or_default();
            let (key, cookie) = (header("X-Key"), header("Cookie"));
            log.lock().unwrap().push((request.url().to_string(), key.clone(), cookie));
            both.wait();
            let set = tiny_http::Header::from_bytes("Set-Cookie", format!("sid=cookie-of-{name}; Path=/")).unwrap();
            let body = format!(r#"{{"token": "new-token-of-{name}", "key": "{key}"}}"#);
            let _ = request.respond(tiny_http::Response::from_string(body).with_header(set));
        }
    });
    (port, seen)
}

struct Panels {
    f: Fixture,
    dev: Seen,
    staging: Seen,
}

fn panels() -> Panels {
    let both = Arc::new(Barrier::new(2));
    let ((dev_port, dev), (staging_port, staging)) = (server("dev", both.clone()), server("staging", both));
    let f = Fixture::new();
    f.shop_dev(&format!("http://127.0.0.1:{dev_port}"), dev_port);
    f.also_allow(staging_port);
    let base = EnvVar { secret: false, ..EnvVar::new("base", format!("http://127.0.0.1:{staging_port}")) };
    f.environments("shop").save(&Environment { name: "staging".into(), variables: vec![base, EnvVar::new("token", STAGING_TOKEN)], ..Default::default() }).unwrap();
    Panels { f, dev, staging }
}

impl Panels {
    /// The same saved request from both panels at once: (dev, staging).
    fn send_both(&self, doc: &RequestDoc) -> [SendOutcome; 2] {
        let sent = ["dev", "staging"].map(|environment| {
            let (context, doc) = (SendContext::new(self.f.ws.clone(), Arc::new(|_| false)), doc.clone());
            std::thread::spawn(move || send_for_user(&context, Some(&path("shop/orders")), &doc, Some(environment)).0)
        });
        sent.map(|thread| thread.join().unwrap())
    }

    fn token(&self, environment: &str) -> String {
        self.f.environments("shop").load(environment).unwrap().variables.into_iter().find(|v| v.key == "token").unwrap().value
    }
}

fn orders() -> RequestDoc {
    RequestDoc { url: "{{base}}/orders".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() }
}

#[test]
fn each_send_uses_its_own_environment() {
    let p = panels();
    let outcomes = p.send_both(&orders());
    for (outcome, (environment, own, other)) in outcomes.iter().zip([("dev", TOKEN, STAGING_TOKEN), ("staging", STAGING_TOKEN, TOKEN)]) {
        let SendOutcome::Sent { response, record } = outcome else { panic!("{outcome:?}") };
        assert_eq!(record.environment.as_deref(), Some(environment));
        assert!(response.body_text().unwrap().contains(own), "each its own answer");
        // What is logged and shown to others names its secret, and knows nothing of the other's.
        let shown = format!("{record:?}");
        assert!(shown.contains("{{token}}") && !shown.contains(own) && !shown.contains(other), "{shown}");
    }
    let seen = |seen: &Seen| seen.lock().unwrap().clone();
    assert_eq!(seen(&p.dev), [("/orders".to_string(), TOKEN.to_string(), String::new())]);
    assert_eq!(seen(&p.staging), [("/orders".to_string(), STAGING_TOKEN.to_string(), String::new())]);
}

#[test]
fn captures_land_in_their_own_environment() {
    let p = panels();
    let doc = RequestDoc { captures: vec![Capture { path: "$.token".into(), into: "token".into(), ..Default::default() }], ..orders() };
    p.f.ws.write_request(&path("shop/orders"), &doc).unwrap();
    confirm_captures(&p.f.ws, &path("shop/orders"), &doc, &[]).unwrap();
    p.send_both(&doc);
    assert_eq!((p.token("dev").as_str(), p.token("staging").as_str()), ("new-token-of-dev", "new-token-of-staging"));
    // The next sends use them, each its own.
    p.send_both(&doc);
    assert_eq!(p.dev.lock().unwrap()[1].1, "new-token-of-dev");
    assert_eq!(p.staging.lock().unwrap()[1].1, "new-token-of-staging");
}

/// Both servers are 127.0.0.1, and cookies do not look at the port: only the environment keeps them apart.
#[test]
fn cookies_do_not_mix() {
    let p = panels();
    p.send_both(&orders());
    p.send_both(&orders());
    assert_eq!(p.dev.lock().unwrap()[1].2, "sid=cookie-of-dev");
    assert_eq!(p.staging.lock().unwrap()[1].2, "sid=cookie-of-staging");
    let store = CookieJarStore::open(&p.f.ws, "shop").unwrap();
    for environment in ["dev", "staging"] {
        assert_eq!(store.list(Some(environment)).unwrap().len(), 1);
    }
}
