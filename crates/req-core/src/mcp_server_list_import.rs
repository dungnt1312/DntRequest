//! Server lists typed or pasted by the owner: the app's own list or the `{"mcpServers": {...}}`
//! shape other clients use. Env and header values are shown as dots; saving a dotted value keeps
//! the one already stored.

use crate::mcp_server_config_store::{McpServerConfig, McpTransport};
use crate::mcp_stderr_log::HIDDEN;
use anyhow::{Result, anyhow, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

fn strings(value: Option<&Value>) -> BTreeMap<String, String> {
    value.and_then(Value::as_object).map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default()
}

/// Accepts both shapes, so a config of another client can be pasted as is.
pub fn parse_server_list(text: &str) -> Result<Vec<McpServerConfig>> {
    let value: Value = serde_json::from_str(text.trim()).map_err(|e| anyhow!("invalid JSON: {e}"))?;
    let Some(servers) = value.get("mcpServers").and_then(Value::as_object) else {
        return serde_json::from_value(value).map_err(|e| anyhow!("invalid configuration shape: {e}"));
    };
    servers
        .iter()
        .map(|(name, cfg)| {
            let transport = if let Some(url) = cfg.get("url").and_then(Value::as_str) {
                McpTransport::Http { url: url.to_string(), headers: strings(cfg.get("headers")) }
            } else if let Some(command) = cfg.get("command").and_then(Value::as_str) {
                let args = cfg.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
                McpTransport::Stdio { command: command.to_string(), args, env: strings(cfg.get("env")) }
            } else {
                bail!("server {name}: needs \"command\" or \"url\"");
            };
            let mut server = McpServerConfig::new(name.clone(), transport);
            server.enabled = cfg.get("disabled").and_then(Value::as_bool) != Some(true);
            Ok(server)
        })
        .collect()
}

/// Names must be there and differ (ignoring case): they name the tools and the stored switches.
pub fn check_names(servers: &[McpServerConfig]) -> Result<()> {
    let mut names = HashSet::new();
    for server in servers {
        ensure!(!server.name.trim().is_empty(), "every server needs a name");
        ensure!(names.insert(server.name.to_lowercase()), "duplicate server name: {}", server.name);
    }
    Ok(())
}

fn secrets_mut(transport: &mut McpTransport) -> &mut BTreeMap<String, String> {
    match transport {
        McpTransport::Stdio { env, .. } => env,
        McpTransport::Http { headers, .. } => headers,
    }
}

/// The list with every env and header value replaced by dots.
pub fn masked(servers: &[McpServerConfig]) -> Vec<McpServerConfig> {
    let mut out = servers.to_vec();
    for server in &mut out {
        secrets_mut(&mut server.transport).values_mut().filter(|v| !v.is_empty()).for_each(|v| *v = HIDDEN.into());
    }
    out
}

/// Puts the stored value back wherever an edited list still shows dots.
pub fn restore_hidden(mut edited: Vec<McpServerConfig>, stored: &[McpServerConfig]) -> Result<Vec<McpServerConfig>> {
    for server in &mut edited {
        let mut old = stored.iter().find(|s| s.name == server.name).map(|o| o.transport.clone());
        for (key, value) in secrets_mut(&mut server.transport) {
            if value == HIDDEN {
                *value = old
                    .as_mut()
                    .and_then(|t| secrets_mut(t).get(key).cloned())
                    .ok_or_else(|| anyhow!("server {}: type the value of {key}; there is none stored to keep", server.name))?;
            }
        }
    }
    Ok(edited)
}

/// What "Save" of the JSON editor does: parse, check names, keep hidden values. The `mcpServers`
/// shape has no tool switches, so those of a server with the same name are kept too.
pub fn import_server_list(text: &str, stored: &[McpServerConfig]) -> Result<Vec<McpServerConfig>> {
    let mut servers = parse_server_list(text)?;
    check_names(&servers)?;
    if serde_json::from_str::<Value>(text.trim()).is_ok_and(|v| v.get("mcpServers").is_some()) {
        for server in &mut servers {
            if let Some(old) = stored.iter().find(|s| s.name == server.name) {
                server.allowed_tools = old.allowed_tools.clone();
                server.confirm_tools = old.confirm_tools.clone();
            }
        }
    }
    restore_hidden(servers, stored)
}

/// `NAME=value` (or `Name: value` when `separator` is ':') lines of the form.
pub fn parse_pairs(text: &str, separator: char) -> Result<BTreeMap<String, String>> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (key, value) = line.split_once(separator).ok_or_else(|| anyhow!("every line needs the form NAME{separator}value"))?;
            ensure!(!key.trim().is_empty(), "a line has no name before \"{separator}\"");
            Ok((key.trim().to_string(), value.trim().to_string()))
        })
        .collect()
}
