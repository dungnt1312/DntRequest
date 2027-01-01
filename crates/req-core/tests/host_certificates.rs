//! Client certificates and private authorities against a real TLS server.

mod tls_common;

use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::host_certificates::{HostCertificate, HostCertificates};
use req_core::item_path::ItemPath;
use req_core::request_model::RequestDoc;
use req_core::request_settings::RequestSettings;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::workspace_store::Workspace;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tls_common::{fixture, https_server};

fn workspace() -> (Workspace, PathBuf) {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("req-certificates-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let ws = Workspace::open(dir.join("ws")).unwrap().with_data_dir(data.clone());
    ws.create_folder(&ItemPath::parse("shop").unwrap()).unwrap();
    (ws, data)
}

fn text(name: &str) -> String {
    fixture(name).to_string_lossy().into_owned()
}

fn entry(host: &str, key: &str, password: &str) -> HostCertificate {
    HostCertificate { host: host.into(), ca_file: text("ca.pem"), cert_file: text("client.pem"), key_file: text(key), key_password: password.into(), allow_agents: true }
}

/// As an agent the user gave leave to (see `entry`).
fn send(ws: &Workspace, url: &str) -> Result<u16, String> {
    send_as(ws, url, Caller::Chat)
}

fn send_as(ws: &Workspace, url: &str, caller: Caller) -> Result<u16, String> {
    let ctx = SendContext::new(ws.clone(), Arc::new(|_| true));
    // The server sets a cookie, which would keep the next send on the allowed hosts.
    let settings = RequestSettings { cookies: false, ..Default::default() };
    let doc = RequestDoc { method: "GET".into(), url: url.into(), settings, ..Default::default() };
    match send_saved(&ctx, &ItemPath::parse("shop/ping").unwrap(), &doc, None, caller) {
        SendOutcome::Sent { response, .. } => Ok(response.status),
        SendOutcome::Failed { error, .. } => Err(error),
        SendOutcome::Denied { reason, .. } | SendOutcome::Blocked { reason, .. } => Err(reason),
    }
}

/// Refused by TLS, not by something else on the way.
fn refused(ws: &Workspace, url: &str) -> bool {
    let error = send(ws, url).expect_err("the server must not be reached");
    assert!(error.starts_with("Couldn't connect") || error.starts_with("Request failed") || error.starts_with("error while"), "{error}");
    true
}

#[test]
fn a_private_authority_and_a_client_certificate_open_the_server() {
    let (ws, data) = workspace();
    let plain = https_server(false);
    let mutual = https_server(true);
    assert!(refused(&ws, &plain), "nobody trusts the test authority");

    HostCertificates::save(&data, HostCertificate { host: "LOCALHOST".into(), ca_file: text("ca.pem"), ..Default::default() }).unwrap();
    assert_eq!(send(&ws, &plain), Ok(200));
    assert!(refused(&ws, &mutual), "no client certificate yet");

    HostCertificates::save(&data, entry("localhost", "client.key", "")).unwrap();
    assert_eq!(send(&ws, &mutual), Ok(200));
    HostCertificates::remove(&data, "localhost").unwrap();
    assert!(refused(&ws, &mutual));
    assert!(HostCertificates::load(&data).unwrap().list().is_empty());
}

#[test]
fn a_certificate_is_only_offered_to_its_own_host_and_port() {
    let (ws, data) = workspace();
    let mutual = https_server(true);
    let port: u16 = mutual.rsplit(':').next().unwrap().parse().unwrap();
    HostCertificates::save(&data, entry("example.test", "client.key", "")).unwrap();
    HostCertificates::save(&data, entry(&format!("localhost:{}", port.wrapping_add(1).max(1)), "client.key", "")).unwrap();
    assert!(refused(&ws, &mutual));
    HostCertificates::save(&data, entry(&format!("localhost:{port}"), "client.key", "")).unwrap();
    assert_eq!(send(&ws, &mutual), Ok(200));
}

#[test]
fn an_encrypted_key_opens_with_its_password_which_is_never_on_disk_in_clear() {
    let (ws, data) = workspace();
    let mutual = https_server(true);
    for wrong in ["", "wrong"] {
        let error = HostCertificates::save(&data, entry("localhost", "client-encrypted.key", wrong)).unwrap_err().to_string();
        assert!(error.contains("password"), "{error}");
    }
    HostCertificates::save(&data, entry("localhost", "client-encrypted.key", "test-pass")).unwrap();
    assert_eq!(send(&ws, &mutual), Ok(200));
    assert_eq!(HostCertificates::load(&data).unwrap().list()[0].key_password, "test-pass");
    for file in std::fs::read_dir(&data).unwrap().flatten().filter(|f| f.path().is_file()) {
        let bytes = std::fs::read(file.path()).unwrap();
        assert!(!bytes.windows(9).any(|w| w == b"test-pass"), "{:?}", file.path());
    }
    assert!(!format!("{:?}", entry("localhost", "k", "test-pass")).contains("test-pass"));
}

#[test]
fn unusable_entries_are_refused_with_a_reason() {
    let (ws, data) = workspace();
    let base = |host: &str| HostCertificate { host: host.into(), ..Default::default() };
    for host in ["", "*.example.com", "a.test/path", "me@a.test"] {
        assert!(HostCertificates::save(&data, HostCertificate { ca_file: text("ca.pem"), ..base(host) }).is_err(), "{host}");
    }
    for (bad, reason) in [
        (base("a.test"), "choose"),
        (HostCertificate { cert_file: text("client.pem"), ..base("a.test") }, "both"),
        (HostCertificate { ca_file: text("missing.pem"), ..base("a.test") }, "couldn't read"),
        (HostCertificate { ca_file: text("client.key"), ..base("a.test") }, "no PEM certificate"),
    ] {
        let error = HostCertificates::save(&data, bad).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
    }
    // A file that disappears later is named in the send error.
    let copy = data.join("ca-copy.pem");
    std::fs::copy(fixture("ca.pem"), &copy).unwrap();
    HostCertificates::save(&data, HostCertificate { ca_file: copy.to_string_lossy().into_owned(), ..base("localhost") }).unwrap();
    std::fs::remove_file(&copy).unwrap();
    assert!(send(&ws, &https_server(false)).unwrap_err().contains("ca-copy.pem"));
}

/// Off until the user ticks it; the user's own sends never need it.
#[test]
fn agents_use_a_client_certificate_only_with_leave() {
    let (ws, data) = workspace();
    let mutual = https_server(true);
    HostCertificates::save(&data, HostCertificate { allow_agents: false, ..entry("localhost", "client.key", "") }).unwrap();
    let mut ctx = common_context(&ws);
    let tool = |ctx: &ToolContext| default_registry().run(ctx, "send_request", &json!({"request": {"url": mutual, "settings": {"cookies": false}}})).map_err(|e| e.to_string());
    for caller in [Caller::Chat, Caller::Mcp] {
        ctx.caller = caller;
        let error = tool(&ctx).unwrap_err();
        assert!(error.contains("only the user may use the client certificate for localhost"), "{error}");
    }
    assert!(send_as(&ws, &mutual, Caller::Schedule).unwrap_err().starts_with("Denied"));
    assert_eq!(send_as(&ws, &mutual, Caller::User), Ok(200));

    // Not by way of the readable list: the leave is in the encrypted file.
    let list = data.join("certificates.json");
    let text = std::fs::read_to_string(&list).unwrap();
    assert!(!text.contains("allow_agents"), "{text}");
    std::fs::write(&list, text.replace("\"host\"", "\"allow_agents\": true, \"host\"")).unwrap();
    assert!(tool(&ctx).is_err());

    HostCertificates::set_allow_agents(&data, "localhost", true).unwrap();
    assert_eq!(tool(&ctx).unwrap()["status"], 200);
    HostCertificates::set_allow_agents(&data, "localhost", false).unwrap();
    assert!(tool(&ctx).is_err());
    assert!(HostCertificates::set_allow_agents(&data, "other.test", true).is_err());
    // An authority alone is no credential.
    let plain = https_server(false);
    HostCertificates::save(&data, HostCertificate { host: "localhost".into(), ca_file: self::text("ca.pem"), ..Default::default() }).unwrap();
    assert_eq!(send(&ws, &plain), Ok(200));
}

/// The server an agent calls first sends it on to the host with the certificate.
#[test]
fn a_redirect_does_not_bring_an_agent_to_the_certificate() {
    let (ws, data) = workspace();
    let mutual = https_server(true);
    HostCertificates::save(&data, HostCertificate { allow_agents: false, ..entry("localhost", "client.key", "") }).unwrap();
    let hop = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let start = format!("http://{}", hop.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for request in hop.incoming_requests() {
            let location = tiny_http::Header::from_bytes("Location", mutual.as_str()).unwrap();
            let _ = request.respond(tiny_http::Response::empty(302).with_header(location));
        }
    });
    assert!(refused(&ws, &start));
    assert_eq!(send_as(&ws, &start, Caller::User), Ok(200));
}

fn common_context(ws: &Workspace) -> ToolContext {
    ToolContext { workspace: ws.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: Caller::Chat, confirm_send: Arc::new(|_| true), log: None, cancel: None, agent: Default::default() }
}
