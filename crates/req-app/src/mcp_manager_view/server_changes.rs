//! Changes of what the owner has set: the list of external servers, and what agents may do through the app's own one.

use super::{ExposeChanged, ManagerSaved, McpManagerView};
use gpui_kit::*;
use req_core::caller_policy::Access;
use req_core::mcp_server_config_store::{McpServerConfig, save_mcp_servers};
use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};

impl McpManagerView {
    pub(super) fn selected_server(&self) -> Option<&McpServerConfig> {
        self.servers.iter().find(|s| Some(&s.name) == self.selected.as_ref())
    }

    pub fn permissions(&self) -> McpPermissions {
        self.expose.permissions
    }

    pub fn set_permission(&mut self, group: ToolGroup, access: Access, cx: &mut Context<Self>) {
        self.expose.permissions.set(group, access);
        // The user has decided anew.
        cx.global::<crate::mcp_runtime::McpRuntime>().session_allows.revoke_group(group);
        self.emit_expose(cx);
    }

    /// Writes the list and brings the hub up to date. `false` (and says why) when it can't be saved.
    pub(super) fn save_servers(&mut self, servers: Vec<McpServerConfig>, cx: &mut Context<Self>) -> bool {
        match save_mcp_servers(&servers) {
            Ok(()) => {
                (self.servers, self.problem) = (servers, None);
                crate::mcp_runtime::apply_servers(None, cx);
                cx.emit(ManagerSaved::Stored);
                cx.notify();
                true
            }
            Err(err) => {
                self.fail(format!("{err:#}"), cx);
                false
            }
        }
    }

    /// One change to one server's settings.
    pub(super) fn change_server(&mut self, name: &str, change: impl FnOnce(&mut McpServerConfig), cx: &mut Context<Self>) {
        let mut servers = self.servers.clone();
        if let Some(server) = servers.iter_mut().find(|s| s.name == name) {
            change(server);
            self.save_servers(servers, cx);
        }
    }

    pub(super) fn emit_expose(&mut self, cx: &mut Context<Self>) {
        cx.emit(ExposeChanged(self.expose.clone()));
        cx.notify();
    }
}
