//! A proxy set for the user's programs (`HTTP_PROXY`) sees `http://` requests in the clear, but
//! only those the allow-list lets out. Alone in its file: the variable counts for the whole process.

mod common;

use common::Fixture;
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn a_proxy_gets_nothing_the_allow_list_stops() {
    let proxy = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = proxy.server_addr().to_ip().unwrap().port();
    // SAFETY: the only test of this process, before any other thread runs.
    unsafe { std::env::set_var("HTTP_PROXY", format!("http://127.0.0.1:{port}")) };
    let f = Fixture::new();
    f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("token", "s3cr3t-value")], ..Default::default() }).unwrap();
    f.trusted("shop").set_allowed_hosts(vec!["http://api.example.test".into()]).unwrap();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    let doc = |host: &str| RequestDoc { url: format!("http://{host}/"), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() };

    let blocked = send(&ctx, &doc("other.test"), Some("shop"), Some("dev"), Caller::User);
    assert!(matches!(blocked, SendOutcome::Blocked { .. }), "{blocked:?}");
    assert!(proxy.recv_timeout(Duration::from_millis(300)).unwrap().is_none());

    let thread = std::thread::spawn(move || {
        let request = proxy.recv_timeout(Duration::from_secs(20)).unwrap().expect("a request");
        let seen = request.headers().iter().any(|h| h.field.equiv("X-Key") && h.value.as_str() == "s3cr3t-value");
        request.respond(tiny_http::Response::from_string("s3cr3t-value")).unwrap();
        seen
    });
    let sent = send(&ctx, &doc("api.example.test"), Some("shop"), Some("dev"), Caller::User);
    assert!(thread.join().unwrap(), "an allowed http:// host is reached through the proxy, as documented");
    assert_eq!(sent.record().response_body.as_deref(), Some("{{token}}"));
}
