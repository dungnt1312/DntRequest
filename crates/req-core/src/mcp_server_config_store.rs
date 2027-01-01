//! The owner's list of external MCP servers: `mcp-servers.json` in the app data folder.

use crate::app_paths::app_data_dir;
use crate::settings_file_recovery::{load_settings, save_settings};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const CONFIG_FILE: &str = "mcp-servers.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpTransport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Http {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub transport: McpTransport,
    /// Tools the AI may use; `None` (old files) means every tool the server offers. Once the owner
    /// switches one off the list is explicit, so tools the server adds later stay off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_tools: Option<Vec<String>>,
    /// Tools the owner is asked about before the AI calls them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirm_tools: Vec<String>,
}

impl McpServerConfig {
    pub fn new(name: impl Into<String>, transport: McpTransport) -> Self {
        Self { name: name.into(), enabled: true, transport, allowed_tools: None, confirm_tools: Vec::new() }
    }

    pub fn allows(&self, tool: &str) -> bool {
        self.allowed_tools.as_ref().is_none_or(|list| list.iter().any(|t| t == tool))
    }

    pub fn asks_before(&self, tool: &str) -> bool {
        self.confirm_tools.iter().any(|t| t == tool)
    }

    /// `all` are the names the server offers now.
    pub fn set_allowed(&mut self, tool: &str, on: bool, all: &[String]) {
        let mut list = self.allowed_tools.clone().unwrap_or_else(|| all.to_vec());
        list.retain(|t| t != tool);
        if on {
            list.push(tool.to_string());
        }
        self.allowed_tools = Some(list);
    }

    pub fn set_asks_before(&mut self, tool: &str, on: bool) {
        self.confirm_tools.retain(|t| t != tool);
        if on {
            self.confirm_tools.push(tool.to_string());
        }
    }
}

/// Empty when there is no file. Of a damaged one the last good copy is used (`settings_file_recovery`), and what the owner
/// wrote is kept.
pub fn load_mcp_servers() -> Vec<McpServerConfig> {
    load_settings(&app_data_dir().join(CONFIG_FILE), Vec::new).unwrap_or_default()
}

pub fn save_mcp_servers(servers: &[McpServerConfig]) -> Result<()> {
    save_settings(&app_data_dir().join(CONFIG_FILE), &servers).context("couldn't save the MCP server list")
}
