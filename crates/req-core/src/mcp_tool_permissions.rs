//! What outside agents may do through the app's own MCP server: every tool belongs to one group,
//! each group is Allow, Ask or Deny. This sits on top of the per-environment caller policy, so
//! the stricter of the two wins.

use crate::caller_policy::Access;
use serde::{Deserialize, Serialize};

/// Part of the answer to a call the user's settings do not let through.
pub(crate) const PERMISSION_DENIED: &str = "tools are denied by the user's MCP permission settings";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolGroup {
    Read,
    Write,
    Send,
    Delete,
}

impl ToolGroup {
    pub const ALL: [ToolGroup; 4] = [ToolGroup::Read, ToolGroup::Write, ToolGroup::Send, ToolGroup::Delete];

    /// `None` for a tool nobody has classified.
    pub fn listed(tool: &str) -> Option<ToolGroup> {
        Some(match tool {
            "list_items" | "list_cookies" | "read_folder_settings" | "read_request" | "list_environments" | "read_environment" | "query_request_log" | "request_stats" | "list_dashboard_panels" | "read_panel_data" | "list_response_examples" | "read_response_example" | "read_response_body" | "read_run_report" | "search_requests" | "list_trash" | "list_projects" => ToolGroup::Read,
            "save_request" | "save_requests" | "save_response_example" | "import_collection" | "clear_cookies" | "save_folder_settings" | "create_folder" | "rename_item" | "move_item" | "restore_item" | "import_curl" | "set_environment_variable" | "set_variables" | "save_dashboard_panel" | "order_items" => ToolGroup::Write,
            "send_request" | "run_collection" | "refresh_panel" => ToolGroup::Send,
            "delete_item" => ToolGroup::Delete,
            // Environments, schedules and what they leave behind.
            "list_scheduled_checks" => ToolGroup::Read,
            "save_environment" | "save_scheduled_check" => ToolGroup::Write,
            "delete_entry" => ToolGroup::Delete,
            _ => return None,
        })
    }

    /// An unclassified tool counts as Delete; the MCP server refuses it whatever the user allows.
    pub fn of(tool: &str) -> ToolGroup {
        Self::listed(tool).unwrap_or(ToolGroup::Delete)
    }

    pub fn label(self) -> &'static str {
        match self {
            ToolGroup::Read => "Read",
            ToolGroup::Write => "Write",
            ToolGroup::Send => "Send",
            ToolGroup::Delete => "Delete",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ToolGroup::Read => "Requests, environment names, log, reports",
            ToolGroup::Write => "Save, move, import, set variables",
            ToolGroup::Send => "Also needs the environment's own permission",
            ToolGroup::Delete => "To the trash; environments always ask",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpPermissions {
    pub read: Access,
    pub write: Access,
    pub send: Access,
    pub delete: Access,
}

/// Changes run without a question; a delete goes to the trash.
impl Default for McpPermissions {
    fn default() -> Self {
        Self { read: Access::Allow, write: Access::Allow, send: Access::Allow, delete: Access::Allow }
    }
}

impl McpPermissions {
    /// The defaults of version 0.4.0.
    pub const STRICT: Self = Self { read: Access::Allow, write: Access::Ask, send: Access::Allow, delete: Access::Deny };

    /// When nobody knows any more what the user chose.
    pub const NOTHING: Self = Self { read: Access::Deny, write: Access::Deny, send: Access::Deny, delete: Access::Deny };

    /// These after a preset of Settings was chosen; Read and Send stay. Strict never loosens; Relaxed is the user's word
    /// to allow, so it lifts a Deny too.
    pub fn with_preset(self, strict: bool) -> Self {
        if strict {
            Self { write: self.write.stricter(Self::STRICT.write), delete: self.delete.stricter(Self::STRICT.delete), ..self }
        } else {
            Self { write: Access::Allow, delete: Access::Allow, ..self }
        }
    }

    /// Whether no group is looser than in Strict.
    pub fn is_strict(&self) -> bool {
        ToolGroup::ALL.into_iter().all(|group| self.access(group).stricter(Self::STRICT.access(group)) == self.access(group))
    }

    pub fn access(&self, group: ToolGroup) -> Access {
        match group {
            ToolGroup::Read => self.read,
            ToolGroup::Write => self.write,
            ToolGroup::Send => self.send,
            ToolGroup::Delete => self.delete,
        }
    }

    pub fn set(&mut self, group: ToolGroup, access: Access) {
        match group {
            ToolGroup::Read => self.read = access,
            ToolGroup::Write => self.write = access,
            ToolGroup::Send => self.send = access,
            ToolGroup::Delete => self.delete = access,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{McpPermissions, ToolGroup};
    use crate::caller_policy::Access::{Allow, Ask, Deny};

    fn of(read: super::Access, write: super::Access, send: super::Access, delete: super::Access) -> McpPermissions {
        McpPermissions { read, write, send, delete }
    }

    #[test]
    fn strict_loosens_nothing_and_leaves_read_and_send() {
        assert_eq!(McpPermissions::default().with_preset(true), McpPermissions::STRICT);
        assert_eq!(of(Ask, Deny, Deny, Allow).with_preset(true), of(Ask, Deny, Deny, Deny));
        assert_eq!(of(Allow, Allow, Allow, Ask).with_preset(true), McpPermissions::STRICT);
    }

    #[test]
    fn relaxed_lifts_a_deny_but_not_of_read_and_send() {
        assert_eq!(McpPermissions::STRICT.with_preset(false), McpPermissions::default());
        assert_eq!(of(Deny, Deny, Ask, Deny).with_preset(false), of(Deny, Allow, Ask, Allow));
    }

    #[test]
    fn stricter_than_strict_is_strict() {
        for permissions in [McpPermissions::STRICT, of(Deny, Deny, Ask, Deny)] {
            assert!(permissions.is_strict(), "{permissions:?}");
        }
        let mut loose = McpPermissions::STRICT;
        loose.set(ToolGroup::Write, Allow);
        assert!(!loose.is_strict() && !of(Allow, Ask, Allow, Ask).is_strict() && !McpPermissions::default().is_strict());
    }
}