//! The sections of the settings window: their groups, order, labels and icons.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsSection {
    Appearance,
    Shortcuts,
    Profiles,
    Storage,
    Permissions,
    AiChat,
    McpServer,
    McpConnections,
    Certificates,
    About,
}

/// Heading and sections; the group without a heading stands below a line.
pub(super) const GROUPS: [(&str, &[SettingsSection]); 4] = [
    ("General", &[SettingsSection::Appearance, SettingsSection::Shortcuts, SettingsSection::Profiles, SettingsSection::Storage]),
    ("Agents", &[SettingsSection::Permissions, SettingsSection::AiChat, SettingsSection::McpServer, SettingsSection::McpConnections]),
    ("Network", &[SettingsSection::Certificates]),
    ("", &[SettingsSection::About]),
];

impl SettingsSection {
    /// Dev aid: `REQ_STUDIO_OPEN_SETTINGS=<section>`.
    pub fn from_dev_env() -> Option<SettingsSection> {
        if !cfg!(debug_assertions) {
            return None;
        }
        Self::by_dev_name(std::env::var("REQ_STUDIO_OPEN_SETTINGS").ok()?.as_str())
    }

    /// The names of before the sections were grouped still work.
    fn by_dev_name(name: &str) -> Option<SettingsSection> {
        Some(match name {
            "appearance" => SettingsSection::Appearance,
            "shortcuts" => SettingsSection::Shortcuts,
            "profiles" => SettingsSection::Profiles,
            "storage" | "data" => SettingsSection::Storage,
            "permissions" | "agent-approvals" => SettingsSection::Permissions,
            "ai-chat" | "ai" => SettingsSection::AiChat,
            "mcp-server" | "mcp" => SettingsSection::McpServer,
            "mcp-connections" => SettingsSection::McpConnections,
            "certificates" => SettingsSection::Certificates,
            "about" => SettingsSection::About,
            _ => return None,
        })
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            SettingsSection::Appearance => "Appearance",
            SettingsSection::Shortcuts => "Shortcuts",
            SettingsSection::Profiles => "Profiles",
            SettingsSection::Storage => "Storage",
            SettingsSection::Permissions => "Permissions",
            SettingsSection::AiChat => "AI chat",
            SettingsSection::McpServer => "MCP server",
            SettingsSection::McpConnections => "MCP connections",
            SettingsSection::Certificates => "Certificates",
            SettingsSection::About => "About",
        }
    }

    pub(super) fn icon(self) -> &'static str {
        match self {
            SettingsSection::Appearance => "sun",
            SettingsSection::Shortcuts => "keyboard",
            SettingsSection::Profiles => "profiles",
            SettingsSection::Storage => "storage",
            SettingsSection::Permissions => "shield",
            SettingsSection::AiChat => "chat",
            SettingsSection::McpServer => "server",
            SettingsSection::McpConnections => "plug",
            SettingsSection::Certificates => "certificate",
            SettingsSection::About => "info",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GROUPS, SettingsSection};

    #[test]
    fn every_section_is_listed_once_and_has_an_icon_of_its_own() {
        let listed: Vec<SettingsSection> = GROUPS.iter().flat_map(|(_, sections)| sections.iter().copied()).collect();
        assert_eq!(listed.len(), SettingsSection::About as usize + 1);
        for (index, section) in listed.iter().enumerate() {
            assert!(!listed[..index].iter().any(|other| other == section || other.icon() == section.icon() || other.label() == section.label()), "{section:?}");
        }
    }

    #[test]
    fn the_dev_names_of_before_still_open_a_section() {
        for name in ["appearance", "ai", "mcp", "agent-approvals", "certificates", "shortcuts", "data", "profiles", "about"] {
            assert!(SettingsSection::by_dev_name(name).is_some(), "{name}");
        }
        assert!(SettingsSection::by_dev_name("nothing").is_none());
    }
}
