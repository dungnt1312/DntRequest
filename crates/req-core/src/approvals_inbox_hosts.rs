//! Sends that were blocked because a host is not allowed, for the Approvals inbox and for the offer on a
//! blocked request. Anybody can get such an entry written by sending somewhere, an agent on purpose, so a
//! yes needs to be an informed one: `HostToAllow` is what the user reads first, and `allow_shown_host`,
//! the only way from a blocked send to the allowed hosts, takes nothing else. For the UI only: no tool,
//! command line option or file calls it.

use crate::approvals_inbox::{PendingItem, PendingKind};
use crate::approvals_inbox_records::{BlockedSend, Noted, Records, edit_records, read_records};
use crate::caller_policy::{Caller, mcp_agent_text};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::egress_guard::{is_pattern_covered, written_out};
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::project_ref::{ProjectKey, ProjectRef};
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};

/// Texts are masked and names only.
#[derive(Clone, Debug, PartialEq)]
pub struct HostToAllow {
    /// Of the record.
    id: u64,
    pub project: ProjectRef,
    /// Exactly what a yes adds to the allowed hosts.
    pub entry: String,
    /// The same with scheme and port: `https://api.example.com:443`.
    pub address: String,
    pub host_and_port: String,
    pub without_tls: bool,
    pub collection: String,
    /// Who tried last.
    pub tried_by: String,
    /// An agent tried, last or earlier.
    pub by_agent: bool,
    /// The agent whose change made a request go to this host; `None` = not known to be one.
    pub written_by: Option<String>,
    /// `None` = one that is not saved.
    pub request: Option<String>,
    /// Secrets the request would send there; `None` = noted by a version that did not keep them.
    pub secrets: Option<Vec<String>>,
    pub reason: String,
}

/// `detail` tells the command line from a schedule and may name an MCP client, in its own words.
pub(crate) fn who(caller: Caller, detail: Option<&str>) -> String {
    match (caller, detail) {
        (Caller::User, _) => "You".to_string(),
        (Caller::Chat, _) => "AI chat".to_string(),
        (Caller::Mcp, client) => mcp_agent_text(client),
        (Caller::Schedule, Some(_)) => "Command line".to_string(),
        (Caller::Schedule, None) => "Schedule".to_string(),
    }
}

fn tried_by(blocked: &BlockedSend) -> String {
    let last = who(blocked.caller, blocked.caller_detail.as_deref());
    if blocked.by_agent() && !blocked.caller.is_agent() { format!("{last}; an agent tried it before") } else { last }
}

/// `None` when allowing a host would not help, or when it is a secret (by now).
fn to_allow(ws: &Workspace, records: &Records, noted: &Noted<BlockedSend>, mask: &SecretSet) -> Option<HostToAllow> {
    let blocked = &noted.what;
    let entry = blocked.host.clone().filter(|host| mask.find(host).is_none())?;
    let written = written_out(&entry)?;
    Some(HostToAllow {
        id: noted.id,
        project: ProjectRef::of(ws).masked(mask),
        address: written.address,
        without_tls: written.without_tls,
        entry,
        collection: blocked.collection.clone()?,
        tried_by: mask.mask(&tried_by(blocked)),
        by_agent: blocked.by_agent(),
        written_by: records.agent_hosts.writer(&written.host_and_port).map(|who| mask.mask(&who)),
        host_and_port: written.host_and_port,
        request: blocked.item_path.as_ref().map(|path| mask.mask(path)),
        secrets: blocked.secrets.as_ref().map(|names| names.iter().map(|name| mask.mask(name)).collect()),
        reason: mask.mask(&blocked.reason),
    })
}

pub(crate) fn blocked_hosts(ws: &Workspace, records: &Records, mask: &SecretSet) -> Result<Vec<PendingItem>> {
    let mut found = Vec::new();
    for noted in records.blocked.iter().rev() {
        let blocked = &noted.what;
        // A collection that is gone sends nothing any more.
        if let Some(name) = &blocked.collection {
            if !ws.collection_dir(name).is_ok_and(|dir| dir.is_dir()) {
                continue;
            }
            let trusted = TrustedCollection::open(ws, name)?;
            if blocked.host.as_ref().is_some_and(|host| is_pattern_covered(host, trusted.allowed_hosts())) {
                continue;
            }
        }
        let host = blocked.host.clone().filter(|host| mask.find(host).is_none());
        let what = host.unwrap_or_else(|| "A host that cannot be shown".to_string());
        let place = blocked.item_path.clone().or(blocked.collection.clone()).unwrap_or_else(|| "outside a collection".to_string());
        let request = blocked.item_path.as_deref().and_then(|path| ItemPath::parse(path).ok());
        let allow = to_allow(ws, records, noted, mask);
        let written = allow.as_ref().and_then(|allow| allow.written_by.as_ref()).map_or_else(String::new, |who| format!("Address last written by: {who}. "));
        let kind = PendingKind::BlockedHost { id: noted.id, collection: blocked.collection.clone(), request, allow: allow.clone() };
        found.push(PendingItem::new(kind, what, place, format!("Tried by: {}. {written}{}", tried_by(blocked), blocked.reason)).noted(noted));
    }
    Ok(found)
}

fn secrets_of(ws: &Workspace) -> Result<SecretSet> {
    workspace_secrets(ws).map_err(|error| error.context("the secrets of the workspace could not be read"))
}

/// What to show for the offer on a request that was just blocked.
pub fn host_to_allow(ws: &Workspace, collection: &str, entry: &str) -> Result<HostToAllow> {
    let (records, mask) = (read_records(ws)?, secrets_of(ws)?);
    let of_this = |noted: &&Noted<BlockedSend>| noted.what.host.as_deref() == Some(entry) && noted.what.collection.as_deref().is_some_and(|name| same_name(name, collection));
    records.blocked.iter().rev().find(of_this).and_then(|noted| to_allow(ws, &records, noted, &mask)).with_context(|| format!("there is no record of a blocked send to {entry}. Send the request again"))
}

/// The user read `shown` and said yes: adds its entry to the allowed hosts of its collection. Refused when
/// the record is gone or says something else by now, for example another request or caller, and for another
/// project than the one that was shown.
pub fn allow_shown_host(ws: &Workspace, shown: &HostToAllow) -> Result<()> {
    ensure!(shown.project.key() == ProjectKey::of(ws), "this host was blocked in another project, so nothing was allowed.");
    let (records, mask) = (read_records(ws)?, secrets_of(ws)?);
    let now = records.blocked.iter().find(|noted| noted.id == shown.id).and_then(|noted| to_allow(ws, &records, noted, &mask));
    ensure!(now.as_ref() == Some(shown), "this entry is out of date, so nothing was allowed. Look at it again.");
    TrustedCollection::open(ws, &shown.collection)?.allow_host(&shown.entry)?;
    edit_records(ws, |records| records.blocked.retain(|noted| noted.id != shown.id)).with_context(|| format!("{} is allowed, but its entry could not be removed", shown.entry))
}
