//! Client of one external MCP server: handshake, tool list, tool calls. The wire is behind
//! `McpChannel` (`mcp_client_stdio`, `mcp_client_http`).

use crate::mcp_client_http::HttpChannel;
use crate::mcp_client_stdio::StdioChannel;
use crate::mcp_jsonrpc::PROTOCOL_VERSION;
use crate::mcp_server_config_store::{McpServerConfig, McpTransport};
use crate::mcp_stderr_log::StderrLog;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// Guards against a server whose `nextCursor` never ends.
const MAX_TOOL_PAGES: usize = 50;

/// One connection that can carry JSON-RPC.
pub(crate) trait McpChannel: Send {
    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value>;
    fn notify(&mut self, method: &str, timeout: Duration) -> Result<()>;
    /// Called once the handshake has agreed on a protocol revision.
    fn set_protocol_version(&mut self, _version: &str) {}
}

#[derive(Clone, Debug)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

pub struct McpClient {
    channel: Mutex<Box<dyn McpChannel>>,
    tools: Vec<McpToolInfo>,
}

/// `REQ_STUDIO_MCP_CONNECT_TIMEOUT_MS` overrides the 15 s (tests).
fn connect_timeout() -> Duration {
    std::env::var("REQ_STUDIO_MCP_CONNECT_TIMEOUT_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map_or(CONNECT_TIMEOUT, Duration::from_millis)
}

impl McpClient {
    pub fn connect(cfg: &McpServerConfig) -> Result<Self> {
        Self::connect_with_log(cfg, &StderrLog::for_server(cfg))
    }

    /// `log` receives the stderr of a stdio server, also when connecting fails.
    pub fn connect_with_log(cfg: &McpServerConfig, log: &StderrLog) -> Result<Self> {
        let timeout = connect_timeout();
        let mut channel: Box<dyn McpChannel> = match &cfg.transport {
            McpTransport::Stdio { command, args, env } => Box::new(StdioChannel::spawn(command, args, env, log.clone())?),
            McpTransport::Http { url, headers } => Box::new(HttpChannel::open(url, headers, timeout)?),
        };
        let tools = handshake(channel.as_mut(), timeout).with_context(|| format!("couldn't connect to MCP server \"{}\"", cfg.name))?;
        Ok(Self { channel: Mutex::new(channel), tools })
    }

    pub fn tools(&self) -> &[McpToolInfo] {
        &self.tools
    }

    /// The MCP result as is, including `isError: true` results (the model reads their text).
    pub fn call(&self, tool: &str, args: &Value) -> Result<Value> {
        let arguments = if args.is_null() { json!({}) } else { args.clone() };
        let mut channel = self.channel.lock().unwrap_or_else(PoisonError::into_inner);
        channel.request("tools/call", json!({"name": tool, "arguments": arguments}), CALL_TIMEOUT)
    }
}

fn handshake(channel: &mut dyn McpChannel, timeout: Duration) -> Result<Vec<McpToolInfo>> {
    let params = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": {"name": "req-studio", "version": env!("CARGO_PKG_VERSION")},
    });
    let hello = channel.request("initialize", params, timeout)?;
    channel.set_protocol_version(hello["protocolVersion"].as_str().unwrap_or(PROTOCOL_VERSION));
    channel.notify("notifications/initialized", timeout)?;

    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_TOOL_PAGES {
        let params = cursor.as_ref().map_or_else(|| json!({}), |c| json!({"cursor": c}));
        let page = channel.request("tools/list", params, timeout)?;
        tools.extend(page["tools"].as_array().into_iter().flatten().filter_map(|tool| {
            Some(McpToolInfo {
                name: tool["name"].as_str()?.to_string(),
                description: tool["description"].as_str().unwrap_or_default().to_string(),
                input_schema: tool["inputSchema"].clone(),
            })
        }));
        cursor = page["nextCursor"].as_str().filter(|c| !c.is_empty()).map(String::from);
        if cursor.is_none() {
            break;
        }
    }
    Ok(tools)
}
