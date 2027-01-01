//! The folder and cookie tools over the real MCP server: permission groups, the central mask, and
//! what an agent may not write into a folder.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_context_attach::response_content;
use req_core::chat_outbound_redaction::{redact_messages, workspace_secrets};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::cookie_jar_store::CookieJarStore;
use req_core::folder_settings::FolderSettings;
use req_core::mcp_server::{McpServerHandle, McpServerOptions, start_mcp_server};
use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::secret_guess_guard::is_locked;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::{Value, json};
use std::sync::Arc;

const SID: &str = "sid-0f1e2d3c4b5a6978";

fn server(f: &Fixture, permissions: McpPermissions) -> McpServerHandle {
    let ctx = f.context(Caller::Mcp);
    start_mcp_server(McpServerOptions { permissions, ..McpServerOptions::new(0, "t") }, Arc::new(move |_: Option<&str>| Ok(ctx.clone()))).unwrap()
}

fn call(server: &McpServerHandle, name: &str, arguments: Value) -> (String, bool) {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://127.0.0.1:{}/mcp", server.port());
    let reply: Value = serde_json::from_str(&client.post(url).header("Authorization", "Bearer t").body(body.to_string()).send().unwrap().text().unwrap()).unwrap();
    (reply["result"]["content"][0]["text"].as_str().unwrap().to_string(), reply["result"]["isError"].as_bool().unwrap())
}

const WRITES: McpPermissions = McpPermissions { read: Access::Allow, write: Access::Allow, send: Access::Allow, delete: Access::Deny };

/// `shop` with a jar holding the session cookie and a harmless short one.
fn with_cookies() -> Fixture {
    let site = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = site.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in site.incoming_requests() {
            let cookie = |text: &str| tiny_http::Header::from_bytes("Set-Cookie", text).unwrap();
            let _ = request.respond(tiny_http::Response::from_string("ok").with_header(cookie(&format!("sid={SID}; Path=/"))).with_header(cookie("theme=dark; Path=/")));
        }
    });
    let f = Fixture::new();
    f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    let sent = send_saved(&ctx, &path("shop/login"), &RequestDoc { url: "{{base}}/".into(), ..Default::default() }, Some("dev"), Caller::User);
    assert!(matches!(sent, SendOutcome::Sent { .. }));
    f
}

#[test]
fn the_new_tools_belong_to_read_and_write() {
    for (tool, group) in [("read_folder_settings", ToolGroup::Read), ("list_cookies", ToolGroup::Read), ("save_folder_settings", ToolGroup::Write), ("clear_cookies", ToolGroup::Write)] {
        assert_eq!(ToolGroup::listed(tool), Some(group), "{tool}");
    }
    let f = with_cookies();
    let server = server(&f, McpPermissions { write: Access::Deny, ..WRITES });
    for (tool, args) in [("save_folder_settings", json!({"path": "shop", "settings": {"base_url": "http://x.test"}})), ("clear_cookies", json!({"collection": "shop", "environment": "dev"}))] {
        assert!(call(&server, tool, args).1, "{tool}");
    }
    assert!(f.ws.read_folder_settings(&path("shop")).unwrap().base_url.is_empty());
    assert_eq!(CookieJarStore::open(&f.ws, "shop").unwrap().list(Some("dev")).unwrap().len(), 2);
    assert!(!call(&server, "read_folder_settings", json!({"path": "shop"})).1);
}

#[test]
fn folder_and_cookie_tools_pass_the_central_mask() {
    let f = with_cookies();
    // Pasted by the user; the cookie value is one of the masked values too.
    let settings = FolderSettings { headers: vec![KeyValue::new("X-A", TOKEN), KeyValue::new("X-B", format!("sid={SID}"))], ..Default::default() };
    f.ws.write_folder_settings(&path("shop"), &settings).unwrap();
    f.ws.write_request(&path("shop/pasted"), &RequestDoc { docs: format!("{SID} {TOKEN}"), ..Default::default() }).unwrap();
    let server = server(&f, WRITES);
    let mut all = String::new();
    for (tool, args) in [
        ("read_folder_settings", json!({"path": "shop"})),
        ("save_folder_settings", json!({"path": "shop", "settings": {"base_url": "http://a.test"}})),
        ("list_cookies", json!({"collection": "shop", "environment": "dev"})),
        ("read_request", json!({"path": "shop/pasted"})),
        ("clear_cookies", json!({"collection": "shop", "environment": "dev"})),
    ] {
        let (text, failed) = call(&server, tool, args);
        assert!(!failed && !text.contains(TOKEN) && !text.contains(SID), "{tool}: {text}");
        all.push_str(&text);
    }
    for shown in ["{{token}}", "{{cookie:sid}}", "\"name\": \"sid\""] {
        assert!(all.contains(shown), "{shown}: {all}");
    }
}

#[test]
fn an_agent_cannot_plant_a_known_value_in_a_folder() {
    let f = with_cookies();
    let server = server(&f, WRITES);
    for value in [TOKEN, SID] {
        let (text, failed) = call(&server, "save_folder_settings", json!({"path": "shop", "settings": {"headers": [{"key": "X", "value": value}]}}));
        assert!(failed && text.starts_with("Refused:") && !text.contains(value), "{text}");
    }
    assert!(f.ws.read_folder_settings(&path("shop")).unwrap().headers.is_empty());
    // A server chose `dark`; an agent that writes the word is not guessing, and is not locked out.
    for _ in 0..10 {
        let (text, failed) = call(&server, "save_folder_settings", json!({"path": "shop", "settings": {"headers": [{"key": "X-Theme", "value": "dark"}]}}));
        assert!(!failed, "{text}");
    }
    assert!(!is_locked(&f.ws, Caller::Mcp));
}

/// It would take the secret's place in the user's own requests without a word.
#[test]
fn a_folder_variable_may_not_be_named_like_a_secret() {
    let f = with_cookies();
    f.ws.create_folder(&path("shop/users")).unwrap();
    let args = |at: &str, name: &str| json!({"path": at, "settings": {"variables": [{"key": name, "value": "mine"}]}});
    let server = server(&f, WRITES);
    for at in ["shop", "shop/users"] {
        let (text, failed) = call(&server, "save_folder_settings", args(at, " token "));
        assert!(failed && text.contains("\"token\" is a secret variable"), "{text}");
        for review in [true, false] {
            let chat = ChatWriteSession::new(f.context(Caller::Chat), review, SharedJournal::default(), 1);
            assert!(chat.run("1", "save_folder_settings", &args(at, "token")).unwrap_err().to_string().contains("secret variable"), "review {review}");
        }
        assert!(f.ws.read_folder_settings(&path(at)).unwrap().variables.is_empty());
    }
    assert!(!call(&server, "save_folder_settings", args("shop", "team")).1);
}

#[test]
fn cookie_values_do_not_reach_the_provider_or_an_attachment() {
    let f = with_cookies();
    let secrets = workspace_secrets(&f.ws).unwrap();
    let mut body = json!({"messages": [{"role": "user", "content": format!("Cookie: sid={SID}")}, {"role": "tool", "content": format!("{{\"sid\":\"{SID}\"}}")}]});
    redact_messages(&mut body, &secrets);
    assert!(!body.to_string().contains(SID) && body.to_string().contains("{{cookie:sid}}"), "{body}");

    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    let sent = send_saved(&ctx, &path("shop/login"), &RequestDoc { url: "{{base}}/".into(), ..Default::default() }, Some("dev"), Caller::User);
    let SendOutcome::Sent { response, .. } = &sent else { panic!("{sent:?}") };
    assert!(response.headers.iter().any(|(_, value)| value.contains(SID)), "the user's own answer has it");
    let attached = response_content(response, &secrets);
    assert!(attached.contains("set-cookie") && !attached.contains(SID), "{attached}");
}
