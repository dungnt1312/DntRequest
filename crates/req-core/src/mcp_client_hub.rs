//! All configured external MCP servers: their connections, state and stderr, one entry per server.
//! A hub is immutable; a change builds a new one that keeps the connections which still fit, so one
//! server is (re)connected at a time. The tools it offers the AI are in `mcp_hub_tools`.

use crate::mcp_action_question::ConfirmAction;
use crate::mcp_client::{McpClient, McpToolInfo};
use crate::mcp_hub_tools::{HubTool, exposed_tools};
use crate::mcp_server_config_store::McpServerConfig;
use crate::mcp_stderr_log::StderrLog;
use anyhow::{Result, anyhow};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) enum Link {
    Off,
    Connected(Arc<McpClient>),
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct HubServer {
    pub config: McpServerConfig,
    pub link: Link,
    pub log: StderrLog,
}

/// What the manager shows about a server.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerState {
    Off,
    Connected,
    Failed(String),
}

#[derive(Default)]
pub struct McpHub {
    pub(crate) servers: Vec<HubServer>,
    pub(crate) tools: Vec<HubTool>,
    /// Asked before a flagged tool runs; without one the call is refused.
    pub(crate) gate: Option<ConfirmAction>,
}

fn connect(cfg: &McpServerConfig, log: &StderrLog) -> Link {
    match McpClient::connect_with_log(cfg, log) {
        Ok(client) => Link::Connected(Arc::new(client)),
        Err(error) => Link::Failed(log.scrub(&format!("{error:#}"))),
    }
}

impl McpHub {
    /// Connects the enabled servers in parallel; those that fail are returned with their error.
    pub fn connect_all(cfgs: &[McpServerConfig]) -> (Self, Vec<(String, String)>) {
        let hub = Self::default().apply(cfgs, None);
        let errors = hub.errors();
        (hub, errors)
    }

    /// The hub for `cfgs`. A server whose transport did not change keeps its connection (or its
    /// failure), except `reconnect`. New and changed ones are connected in parallel (blocking).
    pub fn apply(&self, cfgs: &[McpServerConfig], reconnect: Option<&str>) -> Self {
        let kept = |cfg: &McpServerConfig| {
            self.server(&cfg.name)
                .filter(|old| old.config.transport == cfg.transport && !matches!(old.link, Link::Off))
                .filter(|_| reconnect != Some(cfg.name.as_str()))
        };
        let servers = std::thread::scope(|scope| {
            let handles: Vec<_> = cfgs
                .iter()
                .map(|cfg| {
                    let (link, log, job) = match kept(cfg) {
                        _ if !cfg.enabled => (Link::Off, StderrLog::for_server(cfg), None),
                        Some(old) => (old.link.clone(), old.log.clone(), None),
                        None => {
                            let log = StderrLog::for_server(cfg);
                            let for_thread = log.clone();
                            (Link::Off, log, Some(scope.spawn(move || connect(cfg, &for_thread))))
                        }
                    };
                    (cfg.clone(), link, log, job)
                })
                .collect();
            handles
                .into_iter()
                .map(|(config, link, log, job)| {
                    let link = job.map_or(link, |job| job.join().unwrap_or_else(|_| Link::Failed("internal error while connecting".into())));
                    HubServer { config, link, log }
                })
                .collect()
        });
        Self::assemble(servers, self.gate.clone())
    }

    /// New switches and flags over the same connections; never connects, so it is instant.
    /// Servers not connected yet are left to `apply`.
    pub fn with_policy(&self, cfgs: &[McpServerConfig]) -> Self {
        let servers = cfgs
            .iter()
            .map(|cfg| match self.server(&cfg.name).filter(|old| old.config.transport == cfg.transport) {
                Some(old) => HubServer { config: cfg.clone(), link: if cfg.enabled { old.link.clone() } else { Link::Off }, log: old.log.clone() },
                None => HubServer { config: cfg.clone(), link: Link::Off, log: StderrLog::for_server(cfg) },
            })
            .collect();
        Self::assemble(servers, self.gate.clone())
    }

    pub fn with_gate(mut self, gate: ConfirmAction) -> Self {
        self.gate = Some(gate);
        self
    }

    fn assemble(servers: Vec<HubServer>, gate: Option<ConfirmAction>) -> Self {
        let tools = exposed_tools(&servers);
        Self { servers, tools, gate }
    }

    fn server(&self, name: &str) -> Option<&HubServer> {
        self.servers.iter().find(|s| s.config.name == name)
    }

    pub(crate) fn client(&self, name: &str) -> Option<&McpClient> {
        match &self.server(name)?.link {
            Link::Connected(client) => Some(client),
            _ => None,
        }
    }

    /// `None` when the hub has not heard of the server yet.
    pub fn state(&self, name: &str) -> Option<ServerState> {
        Some(match &self.server(name)?.link {
            Link::Off => ServerState::Off,
            Link::Connected(_) => ServerState::Connected,
            Link::Failed(error) => ServerState::Failed(error.clone()),
        })
    }

    /// Every tool a connected server offers, allowed or not, with its input schema.
    pub fn tools_of(&self, name: &str) -> Vec<McpToolInfo> {
        self.client(name).map(|c| c.tools().to_vec()).unwrap_or_default()
    }

    /// The last stderr lines of a stdio server, oldest first.
    pub fn log_tail(&self, name: &str) -> Vec<String> {
        self.server(name).map(|s| s.log.tail()).unwrap_or_default()
    }

    pub fn errors(&self) -> Vec<(String, String)> {
        self.servers
            .iter()
            .filter_map(|s| match &s.link {
                Link::Failed(error) => Some((s.config.name.clone(), error.clone())),
                _ => None,
            })
            .collect()
    }

    /// Connected servers with the number of tools the AI may use.
    pub fn status(&self) -> Vec<(String, usize)> {
        self.servers
            .iter()
            .filter(|s| matches!(s.link, Link::Connected(_)))
            .map(|s| (s.config.name.clone(), self.tools_of(&s.config.name).iter().filter(|t| s.config.allows(&t.name)).count()))
            .collect()
    }

    /// One call on a connected server; configured values are hidden in the error.
    pub(crate) fn call_server(&self, server: &str, tool: &str, args: &Value) -> Result<Value> {
        let entry = self.server(server).ok_or_else(|| anyhow!("no MCP server named \"{server}\""))?;
        let client = self.client(server).ok_or_else(|| anyhow!("the MCP server \"{server}\" is not connected"))?;
        client.call(tool, args).map_err(|error| anyhow!("{}", entry.log.scrub(&format!("{error:#}"))))
    }

    /// The owner trying a tool from the manager: the raw MCP result, whatever the AI switches say.
    pub fn call_as_user(&self, server: &str, tool: &str, args: &Value) -> Result<Value> {
        self.call_server(server, tool, args)
    }
}
