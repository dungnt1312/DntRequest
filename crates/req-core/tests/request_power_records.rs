//! Multipart and file bodies, inherited settings, cookies and proxies in what is shown of a send:
//! the tool result, the log row, the prompt. Names only, whatever the spelling.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_settings::FolderSettings;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use req_core::request_settings::{ProxySetting, RequestSettings};
use req_core::send_gateway::{SendContext, SendOutcome, SendQuestion, send_saved};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// Mixed case and characters every encoding writes differently.
const SECRET: &str = "AbC/dEf+9876 Zz";

/// Answers with the request as it came, in lower case, and percent-encoded in both cases.
fn respelling_server() -> (String, u16) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut text = request.headers().iter().map(|h| format!("{}: {}\n", h.field, h.value)).collect::<String>();
            request.as_reader().read_to_string(&mut text).unwrap();
            let encoded: String = text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            let every: String = text.bytes().map(|b| format!("%{b:02x}")).collect();
            let _ = request.respond(tiny_http::Response::from_string(format!("{text}\n{}\n{encoded}\n{every}", text.to_lowercase())));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

fn fixture(base: &str, port: u16) -> Fixture {
    let f = Fixture::new();
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", base) }, EnvVar::new("Key", SECRET), EnvVar::new("token", TOKEN)];
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    let settings = FolderSettings { base_url: "{{base}}".into(), headers: vec![KeyValue::new("X-Shared", "{{Key}}")], auth: AuthConfig::Bearer { token: "{{token}}".into() }, ..Default::default() };
    f.ws.write_folder_settings(&path("shop"), &settings).unwrap();
    std::fs::write(f.ws.root().join("shop/photo.txt"), "content of the file").unwrap();
    let parts = vec![MultipartPart::text("{{Key}}", "a {{Key}} b"), MultipartPart::text("plain", "text"), MultipartPart::file("doc", "shop/photo.txt")];
    let doc = RequestDoc { method: "POST".into(), url: "/up".into(), body: RequestBody::Multipart { parts }, ..RequestDoc::new_inheriting() };
    f.ws.write_request(&path("shop/up"), &doc).unwrap();
    f
}

fn assert_no_spelling(text: &str) {
    let lower = text.to_lowercase();
    for trace in ["abc/def", "def+9876", "abc%2fdef", "9876 zz", "9876%20zz", "%41%62%43", "9f8e7d6c5b4a"] {
        assert!(!lower.contains(trace), "{trace}: {text}");
    }
}

#[test]
fn a_multipart_request_with_a_folder_header_shows_names_in_every_spelling() {
    let (base, port) = respelling_server();
    let f = fixture(&base, port);
    let mut ctx = f.context(Caller::Chat);
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    ctx.log = Some(log.clone());
    let result = run(&ctx, "send_request", json!({"path": "shop/up", "environment": "dev"}));
    assert_eq!(result["status"], 200);
    let echoed = result["body"].as_str().unwrap();
    assert!(echoed.contains("a {{Key}} b") && echoed.to_lowercase().contains("x-shared: {{key}}"), "{echoed}");
    assert_no_spelling(&result.to_string());

    log.flush();
    let rows = run(&ctx, "query_request_log", json!({"include_bodies": true})).to_string();
    assert_no_spelling(&rows);
    let row = log.detail(1).unwrap().unwrap();
    assert!(row.request_headers.contains(&("X-Shared".into(), "{{Key}}".into())), "{:?}", row.request_headers);
    assert!(row.request_headers.contains(&("Authorization".into(), "Bearer {{token}}".into())));
    let body = row.request_body.unwrap();
    for part in ["name=\"{{Key}}\"", "a {{Key}} b", "name=\"plain\"\r\n\r\ntext", "filename=\"photo.txt\"", "<file shop/photo.txt, 19 bytes>"] {
        assert!(body.contains(part), "{part}: {body}");
    }
    assert!(!body.contains("content of the file"));
}

#[test]
fn a_binary_body_is_a_name_and_a_size() {
    let (base, port, _) = echo_server();
    let f = fixture(&base, port);
    let doc = RequestDoc { body: RequestBody::Binary { path: "shop/photo.txt".into(), content_type: "text/{{Key}}".into() }, method: "PUT".into(), url: "/b".into(), ..RequestDoc::new_inheriting() };
    // Blocked, so that only the request side speaks.
    f.trusted("shop").set_allowed_hosts(vec![]).unwrap();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    let outcome = send_saved(&ctx, &path("shop/b"), &doc, Some("dev"), Caller::Schedule);
    assert!(matches!(outcome, SendOutcome::Blocked { .. }), "{outcome:?}");
    let record = outcome.record();
    assert_eq!((record.request_body.as_deref(), record.request_bytes), (Some("<file shop/photo.txt, 19 bytes>"), 19));
    assert!(record.request_headers.contains(&("Content-Type".into(), "text/{{Key}}".into())), "{:?}", record.request_headers);
}

/// What the user sees before saying yes; the answer is no.
fn asked(f: &Fixture, doc: &RequestDoc) -> SendQuestion {
    f.mcp_asks();
    let seen = Arc::new(Mutex::new(None));
    let kept = seen.clone();
    let ctx = SendContext::new(
        f.ws.clone(),
        Arc::new(move |q| {
            *kept.lock().unwrap() = Some(q.clone());
            false
        }),
    );
    let outcome = send_saved(&ctx, &path("shop/up"), doc, Some("dev"), Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Denied { .. }), "{outcome:?}");
    seen.lock().unwrap().take().unwrap()
}

#[test]
fn the_prompt_names_folder_secrets_cookies_files_and_the_proxy() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let cookie = tiny_http::Header::from_bytes("Set-Cookie", "sid=cookie-value-123456789; Path=/").unwrap();
            let _ = request.respond(tiny_http::Response::from_string("ok").with_header(cookie));
        }
    });
    let f = fixture(&format!("http://127.0.0.1:{port}"), port);
    let doc = f.ws.read_request(&path("shop/up")).unwrap();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    assert!(matches!(send_saved(&ctx, &path("shop/up"), &doc, Some("dev"), Caller::User), SendOutcome::Sent { .. }));

    let proxied = |url: &str| RequestDoc { settings: RequestSettings { proxy: ProxySetting::Url { url: url.into() }, ..Default::default() }, ..doc.clone() };
    f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}"), "proxy.test:8080".into()]).unwrap();
    let question = asked(&f, &proxied("http://me:{{token}}@proxy.test:8080"));
    let details = &question.details;
    assert_eq!(details.destination, format!("http://127.0.0.1:{port}"));
    assert_eq!(details.path, "/up");
    assert_eq!(details.secrets, ["Key", "token"]);
    assert_eq!(details.cookies, ["for 127.0.0.1: sid"]);
    assert_eq!(details.files, ["shop/photo.txt"]);
    assert!(details.body_bytes > 19);
    assert_eq!(details.proxy.as_deref(), Some("http://proxy.test:8080"));
    let text = format!("{question:?}");
    assert_no_spelling(&text);
    assert!(!text.contains("cookie-value"));

    // A proxy nobody allowed: not even a question.
    for doc in [proxied("http://127.0.0.1:9"), RequestDoc { headers: vec![KeyValue::new("X-Shared", "none")], auth: AuthConfig::None, body: RequestBody::None, ..proxied("http://127.0.0.1:9") }] {
        f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Ask), ..Default::default() }).unwrap();
        let outcome = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| panic!("asked"))), &path("shop/up"), &doc, Some("dev"), Caller::Mcp);
        assert!(matches!(outcome, SendOutcome::Blocked { .. }), "{outcome:?}");
    }
}

/// A proxy address is filled in like any other text, so its error may not repeat a value.
#[test]
fn a_bad_proxy_address_does_not_quote_its_secret() {
    let f = fixture("http://127.0.0.1:9", 9);
    let settings = RequestSettings { proxy: ProxySetting::Url { url: "socks5://{{token}}.test:1".into() }, ..Default::default() };
    f.trusted("shop").set_allowed_hosts(vec!["127.0.0.1:9".into(), format!("{TOKEN}.test:1")]).unwrap();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    let outcome = send_saved(&ctx, &path("shop/up"), &RequestDoc { settings, ..f.ws.read_request(&path("shop/up")).unwrap() }, Some("dev"), Caller::User);
    let SendOutcome::Failed { error, record } = &outcome else { panic!("{outcome:?}") };
    assert!(error.contains("proxy") && !format!("{error}{record:?}").contains(TOKEN), "{error}");
}
