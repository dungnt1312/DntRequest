//! The one registry of tools that work on the workspace. The in-app AI chat (`definitions`, the
//! OpenAI `tools` array) and the MCP server both read and run tools from here.

use crate::agent_environment_choice::AgentEnvironments;
use crate::agent_written_addresses::{collections_in, noting_agent_hosts};
use crate::mcp_tool_permissions::ToolGroup;
use crate::agent_call_trail::AgentCall;
use crate::api_tool_item_guard::ensure_item_path;
use crate::caller_policy::Caller;
use crate::item_path::ItemPath;
use crate::mcp_action_question::ConfirmAction;
use crate::request_log_store::RequestLog;
use crate::send_gateway::ConfirmSend;
use crate::workspace_store::Workspace;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock};

/// What a tool run may touch.
#[derive(Clone)]
pub struct ToolContext {
    pub workspace: Workspace,
    /// What the panel this is about shows; `environment_of_call` decides with it.
    pub environments: AgentEnvironments,
    /// Asks the owner before anything is deleted; `false` means "do not delete".
    pub confirm_delete: ConfirmAction,
    /// Who runs the tools; decides what each environment's policy lets them send.
    pub caller: Caller,
    /// Asks the owner before a send when the policy says so.
    pub confirm_send: ConfirmSend,
    pub log: Option<Arc<RequestLog>>,
    /// Set when whoever started the tools gives up: ends the sends of a run and the one on its way.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Who says to be calling, for the user's eyes only: `caller` alone decides what is allowed.
    pub agent: AgentCall,
}

pub trait ApiTool: Send + Sync {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    /// JSON Schema of the arguments object.
    fn parameters(&self) -> Value;
    /// Short progress text shown to the owner while the tool runs.
    fn label(&self, args: &Value) -> String;
    fn run(&self, ctx: &ToolContext, args: &Value) -> Result<Value>;
}

/// A tool made of plain functions: every built-in tool is one of these.
pub(crate) struct FnTool {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: fn() -> Value,
    pub label: fn(&Value) -> String,
    pub run: fn(&ToolContext, &Value) -> Result<Value>,
}

impl ApiTool for FnTool {
    fn name(&self) -> &'static str {
        self.name
    }
    fn description(&self) -> &'static str {
        self.description
    }
    fn parameters(&self) -> Value {
        (self.parameters)()
    }
    fn label(&self, args: &Value) -> String {
        (self.label)(args)
    }
    fn run(&self, ctx: &ToolContext, args: &Value) -> Result<Value> {
        (self.run)(ctx, args)
    }
}

#[derive(Default)]
pub struct ToolRegistry {
    tools: Vec<Box<dyn ApiTool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// A tool with the name of an earlier one replaces it.
    pub fn register(&mut self, tool: Box<dyn ApiTool>) {
        self.tools.retain(|t| t.name() != tool.name());
        self.tools.push(tool);
    }

    pub fn tools(&self) -> &[Box<dyn ApiTool>] {
        &self.tools
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.tools.iter().map(|t| t.name()).collect()
    }

    pub fn get(&self, name: &str) -> Option<&dyn ApiTool> {
        self.tools.iter().find(|t| t.name() == name).map(|t| t.as_ref())
    }

    /// OpenAI Chat Completions `tools` array.
    pub fn definitions(&self) -> Value {
        self.tools
            .iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name(), "description": t.description(), "parameters": t.parameters()}}))
            .collect()
    }

    pub fn label(&self, name: &str, args: &Value) -> String {
        self.get(name).map_or_else(|| name.to_string(), |t| t.label(args))
    }

    pub fn run(&self, ctx: &ToolContext, name: &str, args: &Value) -> Result<Value> {
        let tool = self.get(name).ok_or_else(|| anyhow!("no tool named \"{name}\""))?;
        // Clearing cookies is a write that changes no address.
        let writes = ToolGroup::of(name) == ToolGroup::Write && name != "clear_cookies";
        let collections = if writes { collections_in(args) } else { Default::default() };
        noting_agent_hosts(&ctx.workspace, ctx.caller, ctx.agent.client.as_deref(), &collections, || tool.run(ctx, args))
    }
}

pub fn default_registry() -> &'static ToolRegistry {
    static REGISTRY: LazyLock<ToolRegistry> = LazyLock::new(|| {
        let mut registry = ToolRegistry::new();
        let tools = crate::api_tool_items::tools()
            .into_iter()
            .chain([crate::api_tool_save_requests::tool(), crate::api_tool_import_collection::tool(), crate::api_tool_save_example::tool()])
            .chain(crate::api_tool_folder_settings::tools())
            .chain([crate::api_tool_send::tool(), crate::api_tool_response_body::tool()])
            .chain(crate::api_tool_run::tools())
            .chain(crate::api_tool_cookies::tools())
            .chain(crate::api_tool_environments::tools())
            .chain(crate::api_tool_trash_and_move::tools())
            .chain(crate::api_tool_monitor::tools())
            .chain(crate::api_tool_dashboard::tools())
            .chain(crate::api_tool_response_examples::tools())
            .chain([crate::api_tool_order_items::tool()])
            .chain([crate::api_tool_refresh_panel::tool()])
            .chain([crate::workspace_search_for_agents::tool(), crate::api_tool_list_projects::tool()])
            .chain([crate::api_tool_save_environment::tool()])
            .chain(crate::api_tool_scheduled_checks::tools())
            .chain([crate::api_tool_delete_entry::tool()]);
        for tool in tools {
            registry.register(Box::new(tool));
        }
        registry
    });
    &REGISTRY
}

/// Schema of an arguments object.
pub(crate) fn object_schema(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required})
}

pub(crate) fn optional_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match &args[key] {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text)),
        _ => Err(anyhow!("argument \"{key}\" must be a string")),
    }
}

pub(crate) fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    optional_str(args, key)?.ok_or_else(|| anyhow!("missing argument \"{key}\""))
}

/// A path an item tool may work on.
pub(crate) fn path_arg(args: &Value, key: &str) -> Result<ItemPath> {
    let path = ItemPath::parse(required_str(args, key)?)?;
    ensure_item_path(&path)?;
    Ok(path)
}

/// A string argument for progress labels, where a missing value must not fail.
pub(crate) fn shown<'a>(args: &'a Value, key: &str) -> &'a str {
    args[key].as_str().unwrap_or("?")
}
