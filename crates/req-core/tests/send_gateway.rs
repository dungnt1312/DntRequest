//! The gateway against real local servers: what reaches them and what comes back masked.

mod common;

use common::Fixture;
use req_core::caller_policy::Caller;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::trusted_collection_store::TrustedCollection;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, SendQuestion, send, send_saved};
use req_core::send_record::SendResult;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "tok-9f8e7d6c5b4a";

type Seen = Arc<Mutex<Vec<String>>>;

/// Echoes path, headers and body. `/go?<url>` answers 307 to that url.
fn server() -> (String, u16, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let headers: String = request.headers().iter().map(|h| format!("{}: {}\n", h.field, h.value)).collect();
            let echo = format!("{}\n{headers}{body}", request.url());
            log.lock().unwrap().push(echo.clone());
            let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
            let _ = match request.url().strip_prefix("/go?") {
                Some(to) => {
                    let location = header("Location", to);
                    request.respond(tiny_http::Response::empty(307).with_header(location))
                }
                None => request.respond(tiny_http::Response::from_string(echo.clone()).with_header(header("X-Echo", TOKEN))),
            };
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

struct Gateway {
    f: Fixture,
    ctx: SendContext,
    asked: Arc<Mutex<Vec<SendQuestion>>>,
}

/// Collection `shop`, environment `dev` with `base`, a secret `token` and a two-letter `pin`.
fn gateway(base: &str, allowed: &[String], production: bool, answer: bool) -> Gateway {
    let f = Fixture::new();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let ctx = SendContext::new(
        f.ws.clone(),
        Arc::new(move |q| {
            log.lock().unwrap().push(q.clone());
            answer
        }),
    );
    TrustedCollection::open(&f.ws, "shop").unwrap().set_allowed_hosts(allowed.to_vec()).unwrap();
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", base) }, EnvVar::new("token", TOKEN), EnvVar::new("pin", "q7")];
    CollectionEnvironments::open(&f.ws, "shop")
        .unwrap()
        .save(&Environment { name: "dev".into(), variables, production, ..Default::default() })
        .unwrap();
    Gateway { f, ctx, asked }
}

impl Gateway {
    fn send(&self, doc: &RequestDoc, caller: Caller) -> SendOutcome {
        send(&self.ctx, doc, Some("shop"), Some("dev"), caller)
    }
}

fn with_header(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() }
}

fn assert_no_secret(outcome: &SendOutcome) {
    let json = serde_json::to_string(outcome.record()).unwrap();
    assert!(!json.contains(TOKEN) && !format!("{outcome:?}").contains(TOKEN), "{json}");
}

#[test]
fn allowed_send_echoes_are_masked() {
    let (base, port, seen) = server();
    let g = gateway(&base, &[format!("127.0.0.1:{port}")], false, true);
    let mut doc = with_header("{{base}}/a/{{token}}");
    doc.method = "POST".into();
    doc.auth = AuthConfig::Basic { username: "alice".into(), password: "{{token}}".into() };
    let outcome = send_saved(&g.ctx, &ItemPath::parse("shop/login").unwrap(), &doc, Some("dev"), Caller::Chat);
    let SendOutcome::Sent { response, record } = &outcome else { panic!("{outcome:?}") };
    assert!(response.body_text().unwrap().contains(TOKEN), "the user sees the real answer");
    assert!(seen.lock().unwrap()[0].contains(TOKEN));
    let view = record.response_view().unwrap();
    let body = view.body.unwrap();
    assert!(body.contains("x-key: {{token}}") && body.contains("Basic {{token}}"), "{body}");
    assert!(view.headers.iter().any(|(k, v)| k == "x-echo" && v == "{{token}}"));
    assert_eq!(record.url, format!("{base}/a/{{{{token}}}}"));
    assert_eq!(record.host, "127.0.0.1");
    assert!(record.request_headers.contains(&("Authorization".into(), "Basic {{token}}".into())), "{record:?}");
    assert_eq!((record.status, record.item_path.as_deref(), record.collection.as_deref()), (Some(200), Some("shop/login"), Some("shop")));
    assert!(g.asked.lock().unwrap().is_empty());
    assert_no_secret(&outcome);
}

#[test]
fn blocked_send_reaches_nobody() {
    let (base, port, seen) = server();
    let g = gateway(&base, &[format!("127.0.0.1:{}", port.wrapping_add(1))], false, true);
    let short = RequestDoc { url: "{{base}}/{{pin}}".into(), ..Default::default() };
    for (doc, name) in [(with_header("{{base}}/x"), "token"), (with_header(&format!("{base}/literal")), "token"), (short, "pin")] {
        let outcome = g.send(&doc, Caller::User);
        let SendOutcome::Blocked { reason, record, .. } = &outcome else { panic!("{outcome:?}") };
        assert!(reason.starts_with(&format!("Blocked: secret \"{name}\" may only be sent to 127.0.0.1:")), "{reason}");
        assert_eq!((record.outcome, record.status), (SendResult::Blocked, None));
        assert!(!serde_json::to_string(record).unwrap().contains("q7"), "{record:?}");
        assert_no_secret(&outcome);
    }
    assert!(seen.lock().unwrap().is_empty());
    let plain = RequestDoc { url: "{{base}}/open".into(), ..Default::default() };
    assert!(matches!(g.send(&plain, Caller::User), SendOutcome::Sent { .. }), "no secret, any host");
}

#[test]
fn redirect_off_the_list_is_not_followed() {
    let (first, port, first_seen) = server();
    let (second, _, second_seen) = server();
    let g = gateway(&first, &[format!("127.0.0.1:{port}")], false, true);
    let doc = with_header(&format!("{{{{base}}}}/go?{second}/stolen"));
    let outcome = g.send(&doc, Caller::User);
    let SendOutcome::Sent { response, .. } = &outcome else { panic!("{outcome:?}") };
    assert_eq!(response.status, 307);
    assert_eq!(first_seen.lock().unwrap().len(), 1);
    assert!(second_seen.lock().unwrap().is_empty());

    // Without a secret the redirect is followed; with one it is, to an allowed host.
    let plain = RequestDoc { url: format!("{first}/go?{second}/landed"), ..Default::default() };
    g.send(&plain, Caller::User);
    assert_eq!(second_seen.lock().unwrap().len(), 1);
    g.send(&with_header(&format!("{{{{base}}}}/go?{first}/again")), Caller::User);
    assert!(first_seen.lock().unwrap().last().unwrap().starts_with("/again"));
}

#[test]
fn policy_denies_and_asks() {
    let (base, port, seen) = server();
    let g = gateway(&base, &[format!("127.0.0.1:{port}")], true, false);
    let mut doc = with_header("{{base}}/x");
    doc.params = vec![KeyValue::new("k", "{{token}}")];
    let outcome = g.send(&doc, Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Denied { .. }), "{outcome:?}");
    assert!(g.asked.lock().unwrap().is_empty());
    assert_no_secret(&outcome);

    let outcome = g.send(&doc, Caller::Chat);
    assert!(matches!(outcome, SendOutcome::Denied { .. }), "{outcome:?}");
    let question = g.asked.lock().unwrap()[0].clone();
    assert_eq!((question.caller, question.method.as_str(), question.url.as_str()), (Caller::Chat, "GET", "{{base}}/x?k={{token}}"));
    assert_eq!(question.environment.as_deref(), Some("dev"));
    assert!(seen.lock().unwrap().is_empty());
    // Nobody may be there to be asked, so a schedule needs an explicit "allow" for production.
    assert!(matches!(g.send(&doc, Caller::Schedule), SendOutcome::Denied { .. }));
    let allow = req_core::caller_policy::CallerPolicy { schedule: Some(req_core::caller_policy::Access::Allow), ..Default::default() };
    g.f.trusted("shop").set_environment_policy("dev", true, allow).unwrap();
    assert!(matches!(g.send(&doc, Caller::Schedule), SendOutcome::Sent { .. }));
}

#[test]
fn errors_are_masked_and_recorded() {
    // Nobody listens there. A port that was free a moment ago may belong to another test by now.
    let port = 1;
    let g = gateway("http://unused.test", &[format!("127.0.0.1:{port}")], false, true);
    let refused = g.send(&with_header(&format!("http://127.0.0.1:{port}/{{{{token}}}}")), Caller::User);
    let invalid = g.send(&RequestDoc { url: "ftp://{{token}}".into(), ..Default::default() }, Caller::User);
    let missing = send(&g.ctx, &with_header("http://a.test"), Some("shop"), Some("ghost"), Caller::User);
    let homeless = send(&g.ctx, &with_header("http://a.test"), None, Some("dev"), Caller::User);
    for outcome in [&refused, &invalid, &missing, &homeless] {
        let SendOutcome::Failed { error, record } = outcome else { panic!("{outcome:?}") };
        assert!(!error.contains(TOKEN) && record.outcome == SendResult::Failed, "{error}");
        assert_no_secret(outcome);
    }
    drop(g.f);
}

#[test]
fn a_blocked_send_offers_the_host_even_when_the_base_url_is_secret() {
    let (base, port, seen) = server();
    let g = gateway(&base, &[], false, true);
    g.f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("base", &base), EnvVar::new("token", TOKEN)], ..Default::default() }).unwrap();
    let outcome = g.send(&with_header("{{base}}/x"), Caller::User);
    let SendOutcome::Blocked { add_host, record, .. } = &outcome else { panic!("{outcome:?}") };
    assert_eq!(add_host.as_deref(), Some(format!("127.0.0.1:{port}").as_str()));
    assert!(!record.url.contains(&base), "{}", record.url);
    assert!(seen.lock().unwrap().is_empty());
}
