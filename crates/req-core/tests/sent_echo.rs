//! The owner's "Sent" view against a real local server: masked by default, real on request, and
//! nothing stored or returned to agents carries the value.

mod common;

use common::{Fixture, TOKEN, echo_server, path};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use req_core::response_markdown_snippet::markdown_snippet;
use req_core::send_gateway::{SendContext, SendOutcome};
use req_core::sent_echo::{masked_request, send_for_user};
use std::sync::Arc;

fn doc() -> RequestDoc {
    RequestDoc {
        url: "{{base}}/things".into(),
        params: vec![KeyValue::new("key", "{{token}}")],
        headers: vec![KeyValue::new("X-Key", "{{token}}")],
        auth: AuthConfig::Basic { username: "me".into(), password: "{{token}}".into() },
        ..Default::default()
    }
}

#[test]
fn echo_is_masked_until_revealed_and_never_stored_unmasked() {
    let f = Fixture::new();
    let (base, port, seen) = echo_server();
    f.shop_dev(&base, port);
    f.ws.write_request(&path("shop/things"), &doc()).unwrap();
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    ctx.log = Some(log.clone());

    let (outcome, echo) = send_for_user(&ctx, Some(&path("shop/things")), &doc(), Some("dev"));
    let SendOutcome::Sent { record, .. } = &outcome else { panic!("{outcome:?}") };
    let echo = echo.expect("sent");

    let masked = echo.masked();
    assert!(masked.url.ends_with("/things?key={{token}}"), "{}", masked.url);
    let text = format!("{} {:?} {:?}", masked.url, masked.headers, masked.body);
    assert!(!text.contains(TOKEN) && text.contains("{{token}}"), "{text}");
    assert!(masked.headers.iter().any(|(k, _)| k == "user-agent"));

    let real = echo.revealed();
    assert!(real.url.contains(TOKEN));
    assert!(real.headers.iter().any(|(k, v)| k == "X-Key" && v == TOKEN));
    // What the server got is what "Reveal" shows.
    assert!(seen.lock().unwrap()[0].contains(TOKEN));

    assert!(!markdown_snippet(record).contains(TOKEN));
    log.flush();
    let rows = log.query(&LogFilter { item_path: Some("shop/things".into()), ..Default::default() }, 10, 0).unwrap();
    let detail = log.detail(rows[0].id).unwrap().unwrap();
    assert!(!format!("{detail:?}").contains(TOKEN));

    let shared = masked_request(&ctx, Some("shop"), None, Some("dev"), &doc()).unwrap();
    let curl = req_core::curl_command::to_curl(&shared).unwrap();
    assert!(!curl.contains(TOKEN) && curl.contains("{{token}}"), "{curl}");
}

#[test]
fn nothing_sent_means_no_echo() {
    let f = Fixture::new();
    let (base, port, _) = echo_server();
    f.shop_dev(&base, port);
    f.trusted("shop").set_allowed_hosts(vec!["elsewhere.test".into()]).unwrap();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    let (outcome, echo) = send_for_user(&ctx, Some(&path("shop/things")), &doc(), Some("dev"));
    assert!(matches!(outcome, SendOutcome::Blocked { .. }), "{outcome:?}");
    assert!(echo.is_none());
}

/// Tools, chat and the MCP server must not reach the call that returns real values.
#[test]
fn only_the_owner_side_calls_send_for_user() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(source).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        if ["api_tool", "llm_", "mcp_"].iter().any(|prefix| name.starts_with(prefix)) {
            let text = std::fs::read_to_string(entry.path()).unwrap();
            assert!(!text.contains("send_for_user") && !text.contains("SentEcho"), "{name}");
            // Neither do agents sign in, see how that is set up, open a WebSocket, or have a file imported.
            // `import_collection` is the one exception: text the agent hands over or a file of a collection folder, as a new
            // collection (`import_text_plan`) or an update of one from an OpenAPI file (`openapi_update_plan`).
            let imports_text = name == "api_tool_import_collection.rs";
            let text = if imports_text { text.replace("openapi_update", "") } else { text };
            let hits = |word: &&str| text.contains(*word) && !(imports_text && *word == "_import::");
            assert!(!["oauth2_flow", "oauth2_settings", "OAuthSettings", "websocket_session", "import_file", "_import::", "openapi_"].iter().any(hits), "{name}");
        }
    }
}

/// The import of agents opens a file in one way only, by the rules for the body files of an agent
/// (`request_file_access::read_file_of_collection`): `import_file::recognise`, which opens any, is not used.
#[test]
fn the_import_of_agents_opens_files_of_collections_only() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let read = |name: &str| std::fs::read_to_string(source.join(name)).unwrap();
    assert!(read("import_text_plan.rs").contains("recognise_text(") && !read("import_text_plan.rs").contains("recognise("));
    assert!(read("openapi_update_plan.rs").contains("recognise_text(") && !read("openapi_update_plan.rs").contains("recognise("));
    for name in ["api_tool_import_collection.rs", "import_source.rs", "openapi_update_plan.rs"] {
        assert!(!read(name).contains("std::fs") && !read(name).contains("File::open"), "{name}");
    }
    assert!(read("import_source.rs").contains("read_file_of_collection("));
}
