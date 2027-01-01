//! Who is sending a request, and what an environment lets each of them do.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Caller {
    User,
    Chat,
    Mcp,
    Schedule,
}

impl Caller {
    /// Decides by itself what to send, and must not learn a secret.
    pub fn is_agent(self) -> bool {
        matches!(self, Caller::Chat | Caller::Mcp)
    }
}

/// How an MCP agent is named to the user. `client` is what it says about itself, which nobody has checked.
pub fn mcp_agent_text(client: Option<&str>) -> String {
    client.map_or_else(|| "MCP agent".to_string(), |client| format!("MCP agent (says: {client})"))
}

impl fmt::Display for Caller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Caller::User => "user",
            Caller::Chat => "chat",
            Caller::Mcp => "mcp",
            Caller::Schedule => "schedule",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Allow,
    Ask,
    Deny,
}

impl Access {
    pub fn stricter(self, other: Self) -> Self {
        // In the order they are declared.
        if other as u8 > self as u8 { other } else { self }
    }
}

/// Explicit choices per caller. A caller left at `None` follows the default, which is stricter
/// for a production environment (a schedule may not send there at all), so switching `production` on tightens everything not set by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CallerPolicy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<Access>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<Access>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<Access>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Access>,
}

impl CallerPolicy {
    pub fn access(&self, caller: Caller, production: bool) -> Access {
        let (chosen, normal, strict) = match caller {
            Caller::User => (self.user, Access::Allow, Access::Ask),
            Caller::Chat => (self.chat, Access::Allow, Access::Ask),
            Caller::Mcp => (self.mcp, Access::Allow, Access::Deny),
            Caller::Schedule => (self.schedule, Access::Allow, Access::Deny),
        };
        chosen.unwrap_or(if production { strict } else { normal })
    }
}
