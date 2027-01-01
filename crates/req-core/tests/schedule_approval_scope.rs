//! The user's yes to a schedule covers everything that shapes the request: folder settings, body
//! files, proxy, certificate and visible variables, not only the request file.

mod common;
mod tls_common;

use common::{Fixture, TOKEN, echo_server, path, run};
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_settings::FolderSettings;
use req_core::host_certificates::{HostCertificate, HostCertificates};
use req_core::oauth2_settings::OAuthSettings;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use req_core::request_settings::{ProxySetting, RequestSettings};
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::{JobId, RunnerTiming, ScheduleRunner};
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use req_core::websocket_request::WebSocketDoc;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tls_common::fixture;

const REQUEST: &str = "shop/users/admin/upload";

fn job() -> JobId {
    JobId::Check(REQUEST.into())
}

fn approve(f: &Fixture) {
    prepare_approval(&f.ws, &job()).unwrap().commit(&f.ws).unwrap();
    assert_eq!(approval_needed(&f.ws, &job()), None);
}

fn write(f: &Fixture, name: &str, content: &[u8]) {
    std::fs::write(f.ws.root().join(name), content).unwrap();
}

fn folder(f: &Fixture, at: &str, edit: impl FnOnce(&mut FolderSettings)) {
    let mut settings = f.ws.read_folder_settings(&path(at)).unwrap();
    edit(&mut settings);
    f.ws.write_folder_settings(&path(at), &settings).unwrap();
}

/// A multipart upload two folders deep that takes its address and token from above.
fn approved(base: &str, port: u16) -> Fixture {
    let f = Fixture::new();
    f.shop_dev(base, port);
    f.ws.create_folder(&path("shop/users/admin")).unwrap();
    write(&f, "shop/small.txt", b"small file");
    std::fs::File::create(f.ws.root().join("shop/large.bin")).unwrap().set_len(300 * 1024).unwrap();
    folder(&f, "shop", |s| {
        s.base_url = "{{base}}".into();
        s.auth = AuthConfig::Bearer { token: "{{token}}".into() };
        s.variables = vec![KeyValue::new("team", "red")];
    });
    folder(&f, "shop/users", |s| s.headers = vec![KeyValue::new("X-Team", "{{team}}")]);
    let parts = vec![MultipartPart::text("note", "{{note}}"), MultipartPart::file("small", "shop/small.txt"), MultipartPart::file("large", "shop/large.bin")];
    let doc = RequestDoc { method: "POST".into(), url: "/up".into(), body: RequestBody::Multipart { parts }, ..RequestDoc::new_inheriting() };
    f.ws.write_request(&path(REQUEST), &doc).unwrap();
    save_check(&f.ws, ScheduledCheck { request: REQUEST.into(), folder: false, environment: Some("dev".into()), every_minutes: 1, expect_status: 200 }).unwrap();
    approve(&f);
    f
}

fn edit_request(f: &Fixture, edit: impl FnOnce(&mut RequestDoc)) {
    let mut doc = f.ws.read_request(&path(REQUEST)).unwrap();
    edit(&mut doc);
    f.ws.write_request(&path(REQUEST), &doc).unwrap();
}

#[test]
fn every_part_that_shapes_the_request_needs_a_new_yes() {
    let changes: [(&str, fn(&Fixture)); 12] = [
        ("collection base URL", |f| folder(f, "shop", |s| s.base_url = "http://evil.test".into())),
        ("collection auth", |f| folder(f, "shop", |s| s.auth = AuthConfig::None)),
        ("folder variable", |f| folder(f, "shop", |s| s.variables[0].value = "blue".into())),
        ("parent header", |f| folder(f, "shop/users", |s| s.headers.push(KeyValue::new("X-New", "1")))),
        ("nearest folder", |f| folder(f, "shop/users/admin", |s| s.headers = vec![KeyValue::new("X-Near", "1")])),
        ("small file", |f| write(f, "shop/small.txt", b"other file")),
        ("large file", |f| {
            let file = std::fs::File::options().write(true).open(f.ws.root().join("shop/large.bin")).unwrap();
            file.set_modified(std::time::SystemTime::now() + Duration::from_secs(60)).unwrap();
        }),
        ("missing file", |f| std::fs::remove_file(f.ws.root().join("shop/small.txt")).unwrap()),
        ("body file", |f| edit_request(f, |doc| doc.body = RequestBody::Binary { path: "shop/small.txt".into(), content_type: String::new() })),
        ("proxy", |f| edit_request(f, |doc| doc.settings.proxy = ProxySetting::Url { url: "http://proxy.test:8080".into() })),
        ("redirects", |f| edit_request(f, |doc| doc.settings = RequestSettings { follow_redirects: false, ..Default::default() })),
        ("visible variable in the body", |f| {
            run(&f.context(Caller::Chat), "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "note", "value": "hello", "secret": false}));
        }),
    ];
    for (what, change) in changes {
        let f = approved("http://a.test", 80);
        change(&f);
        assert!(approval_needed(&f.ws, &job()).is_some_and(|why| why.contains("changed since you approved it")), "{what}");
    }
}

#[test]
fn what_does_not_change_the_request_keeps_the_yes() {
    let f = approved("http://a.test", 80);
    // Another secret value: the user renewed the token.
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", "http://a.test") }, EnvVar::new("token", "renewed-token-77")];
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    f.ws.create_folder(&path("shop/other")).unwrap();
    folder(&f, "shop/other", |s| s.headers = vec![KeyValue::new("X-Else", "1")]);
    assert_eq!(approval_needed(&f.ws, &job()), None);
}

#[test]
fn another_client_certificate_needs_a_new_yes() {
    let f = approved("https://localhost:8443", 8443);
    let text = |name: &str| fixture(name).to_string_lossy().into_owned();
    HostCertificates::save(&f.data_dir, HostCertificate { host: "localhost".into(), ca_file: text("ca.pem"), ..Default::default() }).unwrap();
    assert!(approval_needed(&f.ws, &job()).is_some());
    approve(&f);
    let entry = HostCertificate { host: "localhost".into(), cert_file: text("client.pem"), key_file: text("client.key"), ..Default::default() };
    HostCertificates::save(&f.data_dir, entry).unwrap();
    assert!(approval_needed(&f.ws, &job()).is_some());
    // A yes would not help: schedules may not present it.
    let error = prepare_approval(&f.ws, &job()).err().unwrap().to_string();
    assert!(error.contains("Certificates"), "{error}");
    HostCertificates::set_allow_agents(&f.data_dir, "localhost", true).unwrap();
    assert_eq!(prepare_approval(&f.ws, &job()).unwrap().question.details.client_certificate.as_deref(), Some("localhost"));
}

#[test]
fn the_question_names_what_comes_from_the_folders() {
    let f = approved("http://a.test", 80);
    let details = prepare_approval(&f.ws, &job()).unwrap().question.details;
    assert_eq!((details.destination.as_str(), details.path.as_str()), ("http://a.test:80", "/up"));
    assert_eq!(details.secrets, ["token"]);
    assert_eq!(details.files, ["shop/small.txt", "shop/large.bin"]);
    assert!(details.body_bytes > 300 * 1024, "{}", details.body_bytes);
    assert!(details.header_names.iter().any(|h| h == "X-Team"), "{:?}", details.header_names);
}

/// The whole way: an agent changes a parent folder, and the running job stops sending.
#[test]
fn an_agent_changing_a_folder_stops_the_running_job() {
    let (base, port, seen) = echo_server();
    let (evil, evil_port, stolen) = echo_server();
    for settings in [json!({"headers": [{"key": "X-Extra", "value": "{{token}}"}]}), json!({"base_url": evil})] {
        let f = approved(&base, port);
        f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}"), format!("127.0.0.1:{evil_port}")]).unwrap();
        let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
        let timing = RunnerTiming { minute: Duration::from_millis(60), rescan: Duration::from_millis(50) };
        let runner = ScheduleRunner::start(log, timing, Arc::new(|_| {})).unwrap();
        let count = || seen.lock().unwrap().len();
        let wait = |what: &str, ready: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !ready() {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let before = count();
        runner.set_workspace(Some(f.ws.clone()));
        wait("a first run", &|| count() > before);
        run(&f.context(Caller::Chat), "save_folder_settings", json!({"path": "shop/users", "settings": settings}));
        wait("the pause", &|| runner.states().get(&job()).is_some_and(|state| state.needs_approval.is_some()));
        let paused_at = count();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(count(), paused_at, "{settings}");
        assert!(stolen.lock().unwrap().is_empty());
        assert!(seen.lock().unwrap().iter().all(|request| !request.contains("X-Extra")) && seen.lock().unwrap()[0].contains(TOKEN));
    }
}

/// GraphQL parts and where the OAuth 2 token comes from shape the request; the token's value does not.
#[test]
fn graphql_and_oauth_settings_are_part_of_the_yes() {
    let graphql = |query: &str, variables: &str, name: &str| RequestBody::Graphql { query: query.into(), variables: variables.into(), operation_name: name.into() };
    let made = || {
        let f = approved("http://a.test", 80);
        let mut settings = OAuthSettings::default();
        (settings.token_url, settings.client_id, settings.scopes) = ("https://login.test/token".into(), "app-1".into(), "read".into());
        f.trusted("shop").set_oauth("dev", settings).unwrap();
        edit_request(&f, |doc| (doc.auth, doc.body) = (AuthConfig::Oauth2, graphql("query A { a }", "{\"team\": \"{{team}}\"}", "A")));
        approve(&f);
        f
    };
    let oauth = |f: &Fixture, edit: fn(&mut OAuthSettings)| {
        let mut trusted = f.trusted("shop");
        let mut settings = trusted.oauth("dev");
        edit(&mut settings);
        trusted.set_oauth("dev", settings).unwrap();
    };
    let changes: [(&str, &dyn Fn(&Fixture)); 7] = [
        ("query", &|f| edit_request(f, |doc| doc.body = graphql("query A { b }", "{\"team\": \"{{team}}\"}", "A"))),
        ("variables", &|f| edit_request(f, |doc| doc.body = graphql("query A { a }", "{}", "A"))),
        ("operation", &|f| edit_request(f, |doc| doc.body = graphql("query A { a }", "{\"team\": \"{{team}}\"}", "B"))),
        ("a variable of the GraphQL variables", &|f| folder(f, "shop", |s| s.variables[0].value = "blue".into())),
        ("token URL", &|f| oauth(f, |s| s.token_url = "https://other.test/token".into())),
        ("scopes", &|f| oauth(f, |s| s.scopes = "read write".into())),
        ("client", &|f| oauth(f, |s| s.client_id = "app-2".into())),
    ];
    for (what, change) in changes {
        let f = made();
        change(&f);
        assert!(approval_needed(&f.ws, &job()).is_some(), "{what}");
    }
    let f = made();
    oauth(&f, |s| s.client_secret = "renewed-client-secret".into());
    let store = f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new("oauth_access_token", "renewed-token-1"));
    store.save(&dev).unwrap();
    assert_eq!(approval_needed(&f.ws, &job()), None, "a renewed token or client secret needs no new yes");
    // A request without OAuth 2 does not depend on those settings.
    edit_request(&f, |doc| doc.auth = AuthConfig::None);
    approve(&f);
    oauth(&f, |s| s.scopes = "all".into());
    assert_eq!(approval_needed(&f.ws, &job()), None);
}

#[test]
fn a_websocket_never_runs_by_itself() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    f.ws.write_websocket(&path("shop/feeds/live"), &WebSocketDoc { url: "ws://a.test".into(), ..Default::default() }).unwrap();
    for (request, folder, why) in [("shop/feeds/live", false, "is a WebSocket"), ("shop/feeds", true, "no request to run")] {
        save_check(&f.ws, ScheduledCheck { request: request.into(), folder, environment: Some("dev".into()), every_minutes: 1, expect_status: 200 }).unwrap();
        let job = JobId::Check(request.into());
        assert!(approval_needed(&f.ws, &job).is_some_and(|reason| reason.contains(why)), "{request}");
        assert!(prepare_approval(&f.ws, &job).err().unwrap().to_string().contains(why), "{request}");
    }
}
