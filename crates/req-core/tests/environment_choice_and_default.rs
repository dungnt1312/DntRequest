//! A panel's environment and the collection's default are two things: agents follow the panel, and what a send
//! brings back goes to the environment it was sent with.

mod common;

use common::{Fixture, echo_server, path, run};
use req_core::agent_environment_choice::AgentEnvironments;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::capture_approvals::confirm_captures;
use req_core::collection_settings::CollectionSettings;
use req_core::default_environment_choice::{default_to_first_environment, first_choice};
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_captures::Capture;
use req_core::request_model::RequestDoc;
use req_core::send_gateway::{SendContext, SendOutcome};
use req_core::sent_echo::send_for_user;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::channel;

fn set_default(f: &Fixture, name: &str) {
    CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = Some(name.into())).unwrap();
}

fn add_staging(f: &Fixture, base: &str) {
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", base) }, EnvVar::new("token", "tok-of-staging-1")];
    f.environments("shop").save(&Environment { name: "staging".into(), variables, ..Default::default() }).unwrap();
}

#[test]
fn an_agent_follows_the_panel_not_the_default() {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    add_staging(&f, &format!("{base}/staging"));
    set_default(&f, "dev");
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders".into(), ..Default::default() }).unwrap();
    let agent = |choices: &BTreeMap<String, String>| ToolContext { environments: AgentEnvironments::of_choices(choices), ..f.context(Caller::Chat) };

    // The panel shows the collection and keeps what it showed; then the default changes somewhere else.
    let mut choices = BTreeMap::from([("shop".to_string(), first_choice(&f.ws, "shop").unwrap().unwrap())]);
    set_default(&f, "staging");
    assert_eq!(run(&agent(&choices), "send_request", json!({"path": "shop/orders"}))["environment"], "dev");
    choices.insert("shop".into(), "staging".into());
    set_default(&f, "dev");
    assert_eq!(run(&agent(&choices), "send_request", json!({"path": "shop/orders"}))["environment"], "staging");
    choices.insert("shop".into(), String::new());
    let plain = json!({"collection": "shop", "request": {"url": format!("{base}/plain")}});
    assert_eq!(run(&agent(&choices), "send_request", plain)["environment"], serde_json::Value::Null);
    let urls: Vec<String> = seen.lock().unwrap().iter().map(|request| request.lines().next().unwrap().to_string()).collect();
    assert_eq!(urls, ["/orders", "/staging/orders", "/plain"]);
}

#[test]
fn the_first_environment_of_a_collection_becomes_its_default() {
    let default = |f: &Fixture| CollectionSettings::load_or_create(&f.ws, "shop").unwrap().default_environment;
    let f = Fixture::new();
    add_staging(&f, "http://a.test");
    default_to_first_environment(&f.ws, "shop", "staging").unwrap();
    assert_eq!(default(&f).as_deref(), Some("staging"));
    f.environments("shop").save(&Environment { name: "dev".into(), ..Default::default() }).unwrap();
    default_to_first_environment(&f.ws, "shop", "dev").unwrap();
    assert_eq!(default(&f).as_deref(), Some("staging"), "the second one changes nothing");

    // A collection that has environments and no default was left so by somebody.
    CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = None).unwrap();
    default_to_first_environment(&f.ws, "shop", "dev").unwrap();
    assert_eq!(default(&f), None);
}

#[test]
fn the_first_choice_waits_until_there_is_one() {
    let f = Fixture::new();
    // Environments of an older version move in a moment after the start, with a default.
    assert_eq!(first_choice(&f.ws, "shop").unwrap(), None);
    add_staging(&f, "http://a.test");
    assert_eq!(first_choice(&f.ws, "shop").unwrap().as_deref(), Some(""));
    set_default(&f, "STAGING");
    assert_eq!(first_choice(&f.ws, "shop").unwrap().as_deref(), Some("staging"));
    set_default(&f, "gone");
    assert_eq!(first_choice(&f.ws, "shop").unwrap().as_deref(), Some(""));
    std::fs::write(f.ws.root().join("shop/collection.json"), "{broken").unwrap();
    assert!(first_choice(&f.ws, "shop").is_err());
}

#[test]
fn captures_go_to_the_environment_of_the_send() {
    // Answers only once it is told to.
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let ((arrived, on_arrival), (answer, on_answer)) = (channel(), channel::<()>());
    std::thread::spawn(move || {
        let request = server.recv().unwrap();
        arrived.send(()).unwrap();
        on_answer.recv().unwrap();
        let cookie = tiny_http::Header::from_bytes("Set-Cookie", "sid=cookie-of-the-send; Path=/").unwrap();
        request.respond(tiny_http::Response::from_string(r#"{"token": "tok-of-the-send-1"}"#).with_header(cookie)).unwrap();
    });
    let f = Fixture::new();
    let base = format!("http://127.0.0.1:{port}");
    f.shop_dev(&base, port);
    add_staging(&f, &base);
    set_default(&f, "dev");
    let (login, doc) = (path("shop/login"), RequestDoc { url: "{{base}}/login".into(), captures: vec![Capture { path: "$.token".into(), into: "token".into(), ..Default::default() }], ..Default::default() });
    f.ws.write_request(&login, &doc).unwrap();
    confirm_captures(&f.ws, &login, &doc, &[]).unwrap();

    let context = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    let sending = std::thread::spawn(move || send_for_user(&context, Some(&login), &doc, Some("dev")).0);
    on_arrival.recv().unwrap();
    // The user goes on with another environment while the answer is on its way.
    set_default(&f, "staging");
    answer.send(()).unwrap();
    let SendOutcome::Sent { record, .. } = sending.join().unwrap() else { panic!("not sent") };
    assert_eq!(record.environment.as_deref(), Some("dev"));
    let token = |environment: &str| f.environments("shop").load(environment).unwrap().variables.into_iter().find(|v| v.key == "token").unwrap().value;
    assert_eq!((token("dev").as_str(), token("staging").as_str()), ("tok-of-the-send-1", "tok-of-staging-1"));
    let cookies = |environment: &str| run(&f.context(Caller::Chat), "list_cookies", json!({"collection": "shop", "environment": environment})).to_string();
    assert!(cookies("dev").contains("sid") && !cookies("staging").contains("sid"));
}