//! Who the clients of the app's MCP server say they are. A client names itself in `initialize`; the answer
//! gives it a session id, and calls that carry the id get the name back. The name is the client's own
//! claim and the id is no login (the bearer token is): both are for the user to read, nothing is allowed
//! or refused because of them. A client that sends no id, or one from before a restart, has no name.

use anyhow::{Result, anyhow};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

pub(crate) const SESSION_HEADER: &str = "Mcp-Session-Id";
const MAX_LABEL_CHARS: usize = 40;
/// The one that was quiet for longest goes first.
const MAX_SESSIONS: usize = 200;

/// Name and version as one short line, for example "Claude Code 2.1". Only ASCII letters, digits, space, `.`,
/// `-` and `_` stay: nothing in it looks like the text around it, turns it around or poses as another name.
pub fn client_label(info: &Value) -> Option<String> {
    let given = |key: &str| info[key].as_str().filter(|text| !text.trim().is_empty());
    let name = given("title").or_else(|| given("name"))?;
    // Only the start matters; a megabyte of name is not worth looking at.
    let text: String = format!("{} {}", name.chars().take(200).collect::<String>(), given("version").unwrap_or_default().chars().take(40).collect::<String>());
    let clean = |c: char| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { ' ' };
    let label = text.chars().map(clean).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let label: String = label.chars().take(MAX_LABEL_CHARS).collect();
    Some(label.trim_end().to_string()).filter(|label| label.chars().any(char::is_alphanumeric))
}

/// Eight random hex digits, to tell things of one run of the app apart.
pub(crate) fn short_id() -> Result<String> {
    random_hex::<4>()
}

fn random_hex<const N: usize>() -> Result<String> {
    let mut bytes = [0u8; N];
    getrandom::getrandom(&mut bytes).map_err(|e| anyhow!("cannot make a random id: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct McpSession {
    id: String,
    pub client: Option<String>,
    /// For the user; says nothing about the id.
    pub short: String,
}

/// In memory only.
#[derive(Default)]
pub(crate) struct McpSessions {
    known: Mutex<VecDeque<McpSession>>,
}

impl McpSessions {
    /// The id for the client.
    pub fn start(&self, client_info: &Value) -> Result<String> {
        let session = McpSession { id: random_hex::<16>()?, client: client_label(client_info), short: short_id()? };
        let id = session.id.clone();
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.push_back(session);
        if known.len() > MAX_SESSIONS {
            known.pop_front();
        }
        Ok(id)
    }

    pub fn find(&self, id: &str) -> Option<McpSession> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let at = known.iter().position(|session| session.id == id)?;
        let session = known.remove(at)?;
        known.push_back(session.clone());
        Some(session)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_SESSIONS, McpSessions, client_label};
    use serde_json::json;

    #[test]
    fn a_label_is_one_short_printable_line() {
        let of = |name: &str| client_label(&json!({"name": name, "version": "2.1"}));
        assert_eq!(of("Claude Code").as_deref(), Some("Claude Code 2.1"));
        assert_eq!(of("evil\r\nCaller: You\u{202e}\u{200b}\u{0}").as_deref(), Some("evil Caller You 2.1"));
        assert_eq!(of("x) \"approved\" (by the user").as_deref(), Some("x approved by the user 2.1"), "it cannot close the bracket it stands in");
        assert_eq!(of(&"n".repeat(100_000)).unwrap().chars().count(), 40);
        assert_eq!(client_label(&json!({"name": "claude-code", "title": "Claude Code"})).as_deref(), Some("Claude Code"));
        for nothing in [json!(null), json!({}), json!({"name": 7}), json!({"name": " \n"}), json!({"name": "\u{3164}\u{202e}--"}), json!("text")] {
            assert_eq!(client_label(&nothing), None, "{nothing}");
        }
    }

    #[test]
    fn a_session_in_use_outlives_quiet_ones() {
        let sessions = McpSessions::default();
        let (busy, quiet) = (sessions.start(&json!({"name": "busy"})).unwrap(), sessions.start(&json!({"name": "quiet"})).unwrap());
        for _ in 1..MAX_SESSIONS {
            assert!(sessions.find(&busy).is_some());
            sessions.start(&json!({})).unwrap();
        }
        assert_eq!(sessions.find(&busy).unwrap().client.as_deref(), Some("busy"));
        assert!(sessions.find(&quiet).is_none() && sessions.find("").is_none());
    }
}
