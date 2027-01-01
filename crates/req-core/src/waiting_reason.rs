//! Why a capture or a value panel waits for the user, told from what is on record only: what agents did
//! (`waiting_records`), what the user said yes to, and the yes of an older version, which did not cover the address. What is
//! not on record is "unknown", never guessed.

use crate::agent_written_addresses::AgentHosts;
use crate::approvals_inbox_hosts::who;
use crate::caller_policy::Caller;
use crate::hook_approvals::HookReason;
use crate::shown_text::one_line;
use crate::waiting_records::{MovedAddress, Snapshot, WaitingNotes};

const MAX_ADDRESS_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub enum WaitReason {
    /// An agent made it, or its first capture. `by`: as the user may read it.
    New { by: String },
    /// Something is not as the user confirmed it. `by` = `None`: no agent of this app did it, as far as is known.
    Altered { changed: bool, moved: Option<MovedAddress>, by: Option<String> },
    /// Confirmed in an older version and the same since, but an agent wrote the address it goes to.
    AddressWritten { by: String },
    /// Confirmed in an older version, whose yes did not cover the address. The request is still the same.
    OlderVersion,
    /// A script around a send. By whom is not on record: a file can be changed in many ways.
    Hook(HookReason),
    /// A script writes a variable it has not written in that environment before.
    FirstWrite,
    Unknown,
}

impl WaitReason {
    /// Whether the row starts out ticked. Whatever an agent touched, and whatever nobody knows, takes a tick of the user.
    pub fn starts_ticked(&self) -> bool {
        *self == WaitReason::OlderVersion
    }

    pub fn by_agent(&self) -> bool {
        matches!(self, WaitReason::New { .. } | WaitReason::AddressWritten { .. } | WaitReason::Altered { by: Some(_), .. })
    }

    /// One line for the user.
    pub fn text(&self) -> String {
        match self {
            WaitReason::New { by } => format!("New: written by {by}"),
            WaitReason::AddressWritten { by } => format!("Confirmed in an older version, but the address was written by {by}"),
            WaitReason::Hook(reason) => reason.text().to_string(),
            WaitReason::FirstWrite => "This script has not written this variable here before".to_string(),
            WaitReason::OlderVersion => "From an older version: you confirmed this same request before, but that did not cover the address".to_string(),
            WaitReason::Unknown => "Reason unknown: nothing is on record about who wrote it or whether you confirmed it before".to_string(),
            WaitReason::Altered { changed, moved, by } => {
                let what = match (changed, moved) {
                    (true, Some(moved)) => format!("Request changed and {}", moved.text()),
                    (false, Some(moved)) => { let text = moved.text(); format!("A{}", &text[1..]) }
                    _ => "Request changed".to_string(),
                };
                match by {
                    Some(by) => format!("{what} by {by}"),
                    None => format!("{what}, not on record by whom"),
                }
            }
        }
    }
}

impl MovedAddress {
    /// Starts with "address".
    fn text(&self) -> String {
        let line = |text: &str| one_line(text, MAX_ADDRESS_CHARS);
        let with = self.environment.as_ref().map(|name| format!(" (environment {})", line(name))).unwrap_or_default();
        match &self.from {
            Some(from) if *from == self.to => format!("address behind {}{with} changed, or a folder variable the request uses,", line(from)),
            Some(from) => format!("address moved from {} to {}{with}", line(from), line(&self.to)),
            None => format!("address {}{with} added", line(&self.to)),
        }
    }
}

/// What the reason is told from, read once for a list.
pub(crate) struct Known {
    pub notes: WaitingNotes,
    pub hosts: AgentHosts,
}

fn names(by: &[(Caller, Option<String>)]) -> String {
    let names: Vec<String> = by.iter().map(|(caller, client)| who(*caller, client.as_deref())).collect();
    one_line(&names.join(", "), 300)
}

/// `older_yes`: the vault still has the user's yes of an older version to this same content. `hosts`: `host:port`
/// of everything the yes would cover. `known` = `None`: the records cannot be read.
pub(crate) fn reason_of(known: Option<&Known>, id: &str, now: &Snapshot, older_yes: bool, hosts: &[String]) -> WaitReason {
    let Some(Known { notes, hosts: agent_hosts }) = known else { return WaitReason::Unknown };
    if let Some(touch) = notes.touch(id, now) {
        let by = names(&touch.by);
        return if touch.new { WaitReason::New { by } } else { WaitReason::Altered { changed: touch.changed, moved: touch.moved.clone(), by: Some(by) } };
    }
    if let Some(difference) = notes.difference(id, now) {
        return WaitReason::Altered { changed: difference.changed, moved: difference.moved, by: None };
    }
    if !older_yes || notes.has_yes(id) || notes.more_than_kept {
        return WaitReason::Unknown;
    }
    match hosts.iter().find_map(|host| agent_hosts.writer(host)) {
        Some(by) => WaitReason::AddressWritten { by },
        None => WaitReason::OlderVersion,
    }
}
