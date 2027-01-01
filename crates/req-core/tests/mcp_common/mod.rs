//! The app's MCP server over HTTP and agents that talk to it, for tests that look at what is left behind.

#![allow(dead_code)]

use crate::common::Fixture;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::mcp_server::{McpServerHandle, McpServerOptions, start_mcp_server};
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_log_store::RequestLog;
use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct Server {
    pub handle: McpServerHandle,
    pub log: Arc<RequestLog>,
}

impl Server {
    pub fn start(f: &Fixture, permissions: McpPermissions) -> Self {
        Self::start_with(f, McpServerOptions { permissions, ..McpServerOptions::new(0, "t") }, |ctx| ctx)
    }

    pub fn start_with(f: &Fixture, options: McpServerOptions, change: impl FnOnce(ToolContext) -> ToolContext) -> Self {
        let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
        let ctx = change(ToolContext { log: Some(log.clone()), confirm_delete: Arc::new(|_| false), ..f.context(Caller::Mcp) });
        Self { handle: start_mcp_server(options, Arc::new(move |_: Option<&str>| Ok(ctx.clone()))).unwrap(), log }
    }

    /// The database, its write-ahead file included.
    pub fn bytes_of_the_log(&self, f: &Fixture) -> Vec<Vec<u8>> {
        self.log.flush();
        let files = std::fs::read_dir(&f.dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("log.sqlite"));
        files.map(|e| std::fs::read(e.path()).unwrap()).collect()
    }
}

/// One connected client.
pub struct Agent {
    pub url: String,
    pub session: Option<String>,
}

impl Agent {
    pub fn without_session(server: &Server) -> Self {
        Self { url: format!("http://127.0.0.1:{}/mcp", server.handle.port()), session: None }
    }

    pub fn connect(server: &Server, client_info: Value) -> Self {
        let mut agent = Self::without_session(server);
        let response = agent.post("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client_info}));
        agent.session = response.headers().get("Mcp-Session-Id").map(|id| id.to_str().unwrap().to_string());
        agent
    }

    pub fn post(&self, method: &str, params: Value) -> Response {
        let client = Client::builder().no_proxy().build().unwrap();
        let mut request = client.post(&self.url).header("Authorization", "Bearer t").body(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string());
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        request.send().unwrap()
    }

    /// The text of the answer, and whether it is an error.
    pub fn call(&self, tool: &str, arguments: Value) -> (String, bool) {
        let reply: Value = serde_json::from_str(&self.post("tools/call", json!({"name": tool, "arguments": arguments})).text().unwrap()).unwrap();
        (reply["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{reply}")).to_string(), reply["result"]["isError"].as_bool().unwrap())
    }
}
