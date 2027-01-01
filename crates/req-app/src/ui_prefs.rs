//! UI state remembered between runs (`%APPDATA%\ReqStudio\ui-prefs.json`): theme, panel widths,
//! window position/size, the workspace folder, the environment of each collection and the open request tabs
//! — so the app reopens exactly where the owner left off.

use crate::saved_editor_panels::SavedEditorPanels;
use req_core::app_paths::app_data_dir;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::settings_file_recovery::{load_settings, peek_settings, save_settings};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    /// `None` = follow the system theme.
    pub dark: Option<bool>,
    /// Collection tree hidden (Ctrl+B).
    pub sidebar_collapsed: bool,
    pub pinned: bool,
    /// Window origin + size in logical pixels: [x, y, width, height].
    pub window: Option<[f32; 4]>,
    /// AI chat panel shown on the right (Ctrl+L).
    pub chat_open: bool,
    /// Dragged widths in logical pixels (`None` = default).
    pub sidebar_width: Option<f32>,
    pub chat_width: Option<f32>,
    /// Settings > Font size (`text_size::SCALES`); `None` = 1.0.
    pub font_scale: Option<f32>,
    /// The panels with their projects (`saved_editor_panels`). The fields from `workspace_dir` to `side_by_side`,
    /// but for `recent_workspaces`, repeat the focused one.
    pub panels: Option<SavedEditorPanels>,
    /// Folder holding the collections; `None` = `default_workspace_dir()`.
    pub workspace_dir: Option<String>,
    /// Folders opened before, newest first, each with what was open in it (`app_root_workspaces`).
    pub recent_workspaces: Vec<RecentWorkspace>,
    /// The one active environment of v0.1; only read to pick the default after the migration.
    #[serde(rename = "environment", skip_serializing)]
    pub old_environment: Option<String>,
    /// Selected environment per collection ("" = none chosen on purpose).
    pub environments: BTreeMap<String, String>,
    /// Item paths of the open request tabs, and the active one.
    pub open_tabs: Vec<String>,
    pub active_tab: Option<String>,
    /// Requests opened last, newest first (quick open lists them on an empty query).
    pub recent_requests: Vec<String>,
    /// Folders collapsed in the tree (item paths).
    pub collapsed_folders: Vec<String>,
    /// Folder a request was last saved in with the save dialog.
    pub last_save_folder: Option<String>,
    /// Share of the split taken by the request (the rest is the response).
    pub request_share: Option<f32>,
    /// Request and response side by side instead of stacked (Alt+L).
    pub side_by_side: bool,
    /// Settings > MCP server: the app's own MCP server (off by default), its port (`None` = 47821),
    /// bearer token and what outside agents may do.
    pub mcp_server_enabled: bool,
    pub mcp_server_port: Option<u16>,
    pub mcp_server_token: String,
    /// `None` = the defaults.
    pub mcp_permissions: Option<McpPermissions>,
    /// Range picked in Monitor: "1h", "24h" or "7d" (`None` = 24 h).
    pub monitor_range: Option<String>,
    /// Settings > Storage: how long and how big the request log may get (`None` = the defaults).
    pub log_retention_days: Option<u32>,
    pub log_max_mb: Option<u32>,
}

/// The part of the prefs that belongs to one workspace folder, whether a panel shows it or not.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentWorkspace {
    pub dir: String,
    pub environments: BTreeMap<String, String>,
    pub open_tabs: Vec<String>,
    pub active_tab: Option<String>,
    pub collapsed_folders: Vec<String>,
    pub recent_requests: Vec<String>,
    pub last_save_folder: Option<String>,
}

pub const DEFAULT_RETENTION_DAYS: u32 = 30;
pub const DEFAULT_LOG_MAX_MB: u32 = 500;
pub const RETENTION_DAYS_LIMITS: std::ops::RangeInclusive<u32> = 1..=3650;
pub const LOG_MAX_MB_LIMITS: std::ops::RangeInclusive<u32> = 10..=10_000;

fn prefs_file() -> std::path::PathBuf {
    app_data_dir().join("ui-prefs.json")
}

impl UiPrefs {
    /// A damaged or locked file is not the same as none (`settings_file_recovery`). From any thread, as often as needed.
    pub fn load() -> UiPrefs {
        load_settings(&prefs_file(), Self::when_lost).unwrap_or_default()
    }

    /// For the command line, which repairs nothing and could not tell the user.
    pub fn peek() -> UiPrefs {
        peek_settings(&prefs_file(), Self::when_lost).unwrap_or_default()
    }

    /// The defaults, but agents may do nothing, and no row of the request log goes because its limits are forgotten.
    fn when_lost() -> UiPrefs {
        UiPrefs { mcp_permissions: Some(McpPermissions::NOTHING), log_retention_days: Some(*RETENTION_DAYS_LIMITS.end()), log_max_mb: Some(*LOG_MAX_MB_LIMITS.end()), ..Default::default() }
    }

    /// Best effort; a failed write only loses the remembered layout.
    pub fn save(&self) {
        let _ = self.try_save();
    }

    /// For what the user has just set in Settings, where a failure is shown.
    pub fn try_save(&self) -> anyhow::Result<()> {
        save_settings(&prefs_file(), self)
    }

    /// A hand-edited value outside the limits counts as the nearest allowed one.
    pub fn retention_days(&self) -> u32 {
        self.log_retention_days.unwrap_or(DEFAULT_RETENTION_DAYS).clamp(*RETENTION_DAYS_LIMITS.start(), *RETENTION_DAYS_LIMITS.end())
    }

    pub fn max_log_mb(&self) -> u32 {
        self.log_max_mb.unwrap_or(DEFAULT_LOG_MAX_MB).clamp(*LOG_MAX_MB_LIMITS.start(), *LOG_MAX_MB_LIMITS.end())
    }

    pub fn mcp_permissions(&self) -> McpPermissions {
        self.mcp_permissions.unwrap_or_default()
    }

    pub fn workspace_dir(&self) -> std::path::PathBuf {
        self.workspace_dir.as_ref().map(std::path::PathBuf::from).unwrap_or_else(req_core::app_paths::default_workspace_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::{LOG_MAX_MB_LIMITS, RETENTION_DAYS_LIMITS, UiPrefs};
    use req_core::caller_policy::Access;
    use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};
    use req_core::settings_file_recovery::{load_settings, save_settings};

    /// The file holds rights: whatever happens to it, agents get no more than the user gave them.
    #[test]
    fn damaged_prefs_never_loosen_what_agents_may_do() {
        let dir = std::env::temp_dir().join(format!("req-ui-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("ui-prefs.json");
        let load = || load_settings(&file, UiPrefs::when_lost).unwrap_or_default();
        assert_eq!(load().mcp_permissions(), McpPermissions::default(), "no file: the defaults");

        let strict = UiPrefs { mcp_permissions: Some(McpPermissions::STRICT), mcp_server_enabled: true, log_retention_days: Some(90), ..Default::default() };
        save_settings(&file, &strict).unwrap();
        std::fs::write(&file, [0u8; 500]).unwrap();
        let back = load();
        assert_eq!((back.mcp_permissions(), back.mcp_server_enabled, back.retention_days()), (McpPermissions::STRICT, true, 90));

        std::fs::write(&file, "{").unwrap();
        std::fs::remove_file(dir.join("ui-prefs.last-good.json")).unwrap();
        for _ in 0..2 {
            let lost = load();
            assert!(!lost.mcp_server_enabled && lost.mcp_server_token.is_empty());
            assert!(ToolGroup::ALL.into_iter().all(|group| lost.mcp_permissions().access(group) == Access::Deny));
            assert_eq!((lost.retention_days(), lost.max_log_mb()), (*RETENTION_DAYS_LIMITS.end(), *LOG_MAX_MB_LIMITS.end()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
