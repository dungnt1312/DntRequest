//! The tools of the hub as the AI sees them: named `mcp__<server>__<tool>`, only the allowed
//! ones, and flagged ones run only after the owner says yes.

use crate::caller_policy::Caller;
use crate::mcp_action_question::{ActionQuestion, ConfirmAction};
use crate::mcp_client_hub::{HubServer, Link, McpHub};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

/// Limit of OpenAI-compatible providers for a function name.
const MAX_NAME_CHARS: usize = 64;
const MAX_TEXT_CHARS: usize = 20_000;

pub(crate) struct HubTool {
    exposed: String,
    server: String,
    name: String,
    description: String,
    input_schema: Value,
    allowed: bool,
    confirm: bool,
}

fn sanitized(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

/// Cut to the limit; a number is appended when the cut name is already taken.
fn unique_name(server: &str, tool: &str, taken: &[HubTool]) -> String {
    let full = format!("mcp__{}__{}", sanitized(server), sanitized(tool));
    let mut name: String = full.chars().take(MAX_NAME_CHARS).collect();
    let mut number = 2;
    while taken.iter().any(|t| t.exposed == name) {
        let suffix = format!("_{number}");
        name = full.chars().take(MAX_NAME_CHARS - suffix.len()).collect::<String>() + &suffix;
        number += 1;
    }
    name
}

/// All tools of the connected servers; names do not depend on the switches.
pub(crate) fn exposed_tools(servers: &[HubServer]) -> Vec<HubTool> {
    let mut tools: Vec<HubTool> = Vec::new();
    for server in servers {
        let Link::Connected(client) = &server.link else { continue };
        for info in client.tools() {
            let exposed = unique_name(&server.config.name, &info.name, &tools);
            tools.push(HubTool {
                exposed,
                server: server.config.name.clone(),
                name: info.name.clone(),
                description: info.description.clone(),
                input_schema: info.input_schema.clone(),
                allowed: server.config.allows(&info.name),
                confirm: server.config.asks_before(&info.name),
            });
        }
    }
    tools
}

impl McpHub {
    /// OpenAI tool definitions.
    pub fn definitions(&self) -> Vec<Value> {
        self.tools
            .iter()
            .filter(|t| t.allowed)
            .map(|t| {
                let schema = Some(&t.input_schema).filter(|s| s.is_object()).cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                json!({"type": "function", "function": {"name": t.exposed, "description": t.description, "parameters": schema}})
            })
            .collect()
    }

    pub fn owns(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.allowed && t.exposed == name)
    }

    /// A call by the AI: `{"text": ..., "is_error": bool}`.
    pub fn call(&self, name: &str, args: &Value) -> Result<Value> {
        self.call_asking(name, args, self.gate.as_ref())
    }

    /// `call` with the caller's own way to ask, for example one that "Stop" answers with "no".
    pub fn call_asking(&self, name: &str, args: &Value, gate: Option<&ConfirmAction>) -> Result<Value> {
        let tool = self.tools.iter().find(|t| t.allowed && t.exposed == name).ok_or_else(|| anyhow!("no MCP tool named \"{name}\""))?;
        if tool.confirm {
            // The secrets of the workspace are not known here; `ChatWriteSession::run_external` hides them.
            let question = ActionQuestion::of_external(Caller::Chat, &format!("Call {} of MCP server {}", tool.name, tool.server), args);
            if !gate.is_some_and(|ask| ask(&question)) {
                bail!("the user did not allow this call. Do not retry it.");
            }
        }
        Ok(flatten_result(&self.call_server(&tool.server, &tool.name, args)?))
    }
}

fn flatten_result(result: &Value) -> Value {
    let parts: Vec<String> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| match part["text"].as_str() {
            Some(text) => text.to_string(),
            None => format!("[content of type {} can't be shown]", part["type"].as_str().unwrap_or("?")),
        })
        .collect();
    let mut text = parts.join("\n");
    if parts.is_empty() && !result["structuredContent"].is_null() {
        text = result["structuredContent"].to_string();
    }
    if let Some((cut, _)) = text.char_indices().nth(MAX_TEXT_CHARS) {
        text.truncate(cut);
    }
    json!({"text": text, "is_error": result["isError"].as_bool().unwrap_or(false)})
}
