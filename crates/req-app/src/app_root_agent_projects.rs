//! `AppRoot` tells those who act for an agent what the panels show: the AI chat and the app's own MCP server.
//! Call it whenever a panel comes, goes, gets the focus or changes its environment.

use crate::app_root::AppRoot;
use crate::mcp_runtime::McpRuntime;
use crate::open_projects::known_roots;
use gpui_kit::*;
use req_core::mcp_call_target::open_projects_for_agents;
use std::sync::PoisonError;

impl AppRoot {
    pub(crate) fn share_panels_with_agents(&self, cx: &mut Context<Self>) {
        let panels: Vec<_> = self.panels.iter().map(|panel| panel.workbench.clone()).collect();
        let shown = panels.iter().map(|panel| panel.read(cx)).filter_map(|panel| Some((panel.workspace()?, panel.agent_environments())));
        let open = open_projects_for_agents(shown, &known_roots(cx));
        cx.global::<McpRuntime>().shared.lock().unwrap_or_else(PoisonError::into_inner).open = open;
        let focused = self.workbench().clone();
        self.chat.update(cx, |chat, cx| chat.set_panels(&panels, &focused, cx));
    }
}