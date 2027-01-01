//! A request tab sent with dev moves to a panel that uses staging: from then on it is a request of staging, and what
//! waited for a yes in the first panel goes on waiting in the second.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::capture_approvals::{confirm_captures, pending_captures};
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_captures::Capture;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome};
use req_core::sent_echo::send_for_user;
use std::sync::{Arc, Mutex};

const STAGING_TOKEN: &str = "tok-of-staging-1";

/// X-Key of every request.
type Seen = Arc<Mutex<Vec<String>>>;

/// Answers with a new token of its own.
fn server(name: &'static str) -> (u16, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let key = request.headers().iter().find(|h| h.field.equiv("X-Key")).map(|h| h.value.to_string()).unwrap_or_default();
            log.lock().unwrap().push(key);
            let _ = request.respond(tiny_http::Response::from_string(format!(r#"{{"token": "new-token-of-{name}"}}"#)));
        }
    });
    (port, seen)
}

struct Project {
    f: Fixture,
    dev: Seen,
    staging: Seen,
}

fn project() -> Project {
    let ((dev_port, dev), (staging_port, staging)) = (server("dev"), server("staging"));
    let f = Fixture::new();
    f.shop_dev(&format!("http://127.0.0.1:{dev_port}"), dev_port);
    f.also_allow(staging_port);
    let base = EnvVar { secret: false, ..EnvVar::new("base", format!("http://127.0.0.1:{staging_port}")) };
    f.environments("shop").save(&Environment { name: "staging".into(), variables: vec![base, EnvVar::new("token", STAGING_TOKEN)], ..Default::default() }).unwrap();
    Project { f, dev, staging }
}

impl Project {
    /// As a tab sends: `doc` is what its inputs hold, `waiting` the captures it carries without a yes.
    fn send(&self, doc: &RequestDoc, waiting: &[Capture], environment: &str) {
        let mut context = SendContext::new(self.f.ws.clone(), Arc::new(|_| false));
        context.unconfirmed_captures = Some(waiting.to_vec());
        let (outcome, _) = send_for_user(&context, Some(&path("shop/orders")), doc, Some(environment));
        let SendOutcome::Sent { record, .. } = outcome else { panic!("{outcome:?}") };
        assert_eq!(record.environment.as_deref(), Some(environment));
    }

    fn token(&self, environment: &str) -> String {
        self.f.environments("shop").load(environment).unwrap().variables.into_iter().find(|v| v.key == "token").unwrap().value
    }
}

fn orders() -> RequestDoc {
    let capture = Capture { path: "$.token".into(), into: "token".into(), ..Default::default() };
    RequestDoc { url: "{{base}}/orders".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], captures: vec![capture], ..Default::default() }
}

#[test]
fn a_moved_tab_sends_and_captures_with_the_new_environment() {
    let p = project();
    p.f.ws.write_request(&path("shop/orders"), &orders()).unwrap();
    confirm_captures(&p.f.ws, &path("shop/orders"), &orders(), &[]).unwrap();
    p.send(&orders(), &[], "dev");
    assert_eq!((p.token("dev").as_str(), p.token("staging").as_str()), ("new-token-of-dev", STAGING_TOKEN));
    p.send(&orders(), &[], "staging");
    assert_eq!((p.token("dev").as_str(), p.token("staging").as_str()), ("new-token-of-dev", "new-token-of-staging"));
    assert_eq!(*p.dev.lock().unwrap(), [TOKEN]);
    assert_eq!(*p.staging.lock().unwrap(), [STAGING_TOKEN], "neither the token of dev nor the one captured there");
}

#[test]
fn an_unconfirmed_capture_stays_unconfirmed_after_a_move() {
    let p = project();
    // Somebody else wrote it.
    p.f.ws.write_request(&path("shop/orders"), &orders()).unwrap();
    let waiting = pending_captures(&p.f.ws, &path("shop/orders"), &orders()).unwrap();
    assert_eq!(waiting, orders().captures);
    p.send(&orders(), &waiting, "dev");
    p.send(&orders(), &waiting, "staging");
    assert_eq!((p.token("dev").as_str(), p.token("staging").as_str()), (TOKEN, STAGING_TOKEN), "nothing is stored without a yes");
    assert_eq!(pending_captures(&p.f.ws, &path("shop/orders"), &orders()).unwrap(), waiting, "and sending is no yes");
}