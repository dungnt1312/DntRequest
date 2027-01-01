//! The MCP servers of two profiles at once: each on its own port, with its own token and its own collections.

mod profile_common;

use profile_common::AppData;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::item_path::ItemPath;
use req_core::mcp_server::{McpServerHandle, McpServerOptions, start_mcp_server};
use req_core::profile_registry::ProfileColor;
use req_core::request_model::RequestDoc;
use req_core::workspace_store::Workspace;
use serde_json::json;
use std::net::TcpListener;
use std::path::Path;
use std::sync::Arc;

fn serve(folder: &Path, request: &str, port: u16, token: &str) -> anyhow::Result<McpServerHandle> {
    let workspace = Workspace::open(folder).unwrap();
    workspace.write_request(&ItemPath::parse(request).unwrap(), &RequestDoc::default()).unwrap();
    let context = ToolContext { workspace, environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: Caller::Mcp, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() };
    start_mcp_server(McpServerOptions::new(port, token), Arc::new(move |_: Option<&str>| Ok(context.clone())))
}

fn call(server: &McpServerHandle, token: &str, path: &str) -> (u16, String) {
    let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read_request", "arguments": {"path": path}}});
    let answer = client.post(format!("http://127.0.0.1:{}/mcp", server.port())).bearer_auth(token).body(body.to_string()).send().unwrap();
    (answer.status().as_u16(), answer.text().unwrap())
}

#[test]
fn a_token_of_one_profile_opens_nothing_of_another() {
    let app = AppData::new();
    let free = |port: u16| TcpListener::bind(("127.0.0.1", port)).is_ok();
    let [one, two] = ["One", "Two"].map(|name| app.store.create(name, ProfileColor::Sky, &free).unwrap());
    let (first_port, second_port) = (one.mcp_port.unwrap(), two.mcp_port.unwrap());
    assert_ne!(first_port, second_port);
    let first = serve(&app.base.join("c1"), "shop/only-in-one", first_port, "token-of-one").unwrap();
    let second = serve(&app.base.join("c2"), "shop/only-in-two", second_port, "token-of-two").unwrap();

    assert!(call(&first, "token-of-one", "shop/only-in-one").1.contains("\"isError\":false"));
    assert!(call(&second, "token-of-two", "shop/only-in-two").1.contains("\"isError\":false"));
    assert_eq!((call(&second, "token-of-one", "shop/only-in-two").0, call(&first, "token-of-two", "shop/only-in-one").0), (401, 401));
    assert!(call(&second, "token-of-two", "shop/only-in-one").1.contains("\"isError\":true"));

    // A port that is taken stays an error; the server does not move by itself.
    assert!(serve(&app.base.join("c2"), "shop/again", first_port, "token-of-two").is_err());
}
