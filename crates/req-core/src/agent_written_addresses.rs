//! Which hosts an agent brought up: its change made a request go there, or it tried to send there itself. The
//! question "Allow secrets to go to this host?" says so, whoever sends in the end. Noted by the code that runs
//! the agent's change, never on somebody's word. Kept with the inbox records, as hashes, since a secret can be
//! part of an address.

use crate::approvals_inbox_hosts::who;
use crate::approvals_inbox_records::{Records, edit_records};
use crate::caller_policy::Caller;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::request_destination::{environments_of, hosts_of_places, places};
use crate::waiting_records::{note_agent_change, snapshots_of};
use crate::workspace_store::Workspace;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// None is ever dropped: past this many, no host can be said to be free of agents.
const MAX_HOSTS: usize = 500;
const UNKNOWN_WRITER: &str = "not known; agents wrote more addresses than are remembered, so one cannot be ruled out";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AgentHost {
    hash: String,
    caller: Caller,
    client: Option<String>,
    /// Else it only tried to send there.
    wrote: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct AgentHosts {
    hosts: Vec<AgentHost>,
    more_than_kept: bool,
}

fn hash(host_and_port: &str) -> String {
    Sha256::digest(host_and_port.to_ascii_lowercase()).iter().map(|byte| format!("{byte:02x}")).collect()
}

impl AgentHosts {
    fn add(&mut self, host: AgentHost) {
        if let Some(known) = self.hosts.iter_mut().find(|known| known.hash == host.hash) {
            // Who wrote it says more than who tried it.
            if host.wrote || !known.wrote {
                *known = host;
            }
        } else if self.hosts.len() < MAX_HOSTS {
            self.hosts.push(host);
        } else {
            self.more_than_kept = true;
        }
    }

    /// A host without a port stands for both default ones.
    fn find(&self, host_and_port: &str) -> Option<&AgentHost> {
        let has_port = host_and_port.rsplit_once(':').is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
        let wanted = if has_port { vec![hash(host_and_port)] } else { vec![hash(&format!("{host_and_port}:80")), hash(&format!("{host_and_port}:443"))] };
        self.hosts.iter().find(|known| wanted.contains(&known.hash))
    }

    pub fn tried(&self, host_and_port: &str) -> bool {
        self.find(host_and_port).is_some_and(|known| !known.wrote)
    }

    /// Words for who made a request go there; `None` = no agent.
    pub fn writer(&self, host_and_port: &str) -> Option<String> {
        match self.find(host_and_port) {
            Some(known) if known.wrote => Some(who(known.caller, known.client.as_deref())),
            _ => self.more_than_kept.then(|| UNKNOWN_WRITER.to_string()),
        }
    }
}

/// An agent's own send there was blocked.
pub(crate) fn note_tried(records: &mut Records, host_and_port: &str, caller: Caller, client: Option<&str>) {
    records.agent_hosts.add(AgentHost { hash: hash(host_and_port), caller, client: client.map(String::from), wrote: false });
}

/// `host:port` of everything the requests of `collections` go to, with each environment and without one.
fn hosts_of(ws: &Workspace, collections: &BTreeSet<String>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for collection in collections {
        // What cannot be read is not sent; a new collection has nothing yet.
        let paths = ItemPath::parse(collection).and_then(|path| ws.request_paths_in(&path)).unwrap_or_default();
        let environments = if paths.is_empty() { Vec::new() } else { environments_of(ws, collection).unwrap_or_default() };
        for path in paths {
            let (Ok(doc), Ok(inherited)) = (ws.read_request(&path), Inherited::of_request(ws, &path)) else { continue };
            let sent = inherited.apply(&doc);
            found.extend(hosts_of_places(&places(&sent, &inherited, environments.iter().map(Some).chain([None]))));
        }
    }
    found
}

/// Whether `hosts_of` and `snapshots_of` see all of `collections`; one that is not there yet has nothing to see.
pub(crate) fn can_be_listed(ws: &Workspace, collections: &BTreeSet<String>) -> bool {
    let paths = collections.iter().filter_map(|collection| ItemPath::parse(collection).ok());
    paths.filter(|path| ws.folder(path).is_ok_and(|folder| folder.is_dir())).all(|path| ws.request_paths_in(&path).is_ok())
}

/// Runs `write`, a change an agent makes in `collections`, and notes the hosts that nothing there went to before,
/// and what it did to captures and value panels, which may wait for the user now (`waiting_records`).
pub(crate) fn noting_agent_hosts<T>(ws: &Workspace, caller: Caller, client: Option<&str>, collections: &BTreeSet<String>, write: impl FnOnce() -> Result<T>) -> Result<T> {
    if !caller.is_agent() || collections.is_empty() {
        return write();
    }
    let items = || workspace_secrets(ws).ok().map(|mask| snapshots_of(ws, collections, &mask));
    let (before, items_before) = (hosts_of(ws, collections), items());
    let written = write();
    let items_after = items();
    // Also after a failure: a part of it may be done.
    let new: Vec<String> = hosts_of(ws, collections).difference(&before).cloned().collect();
    if !new.is_empty() || items_before.is_none() || items_before != items_after {
        let noted = edit_records(ws, |records| {
            new.iter().for_each(|host| records.agent_hosts.add(AgentHost { hash: hash(host), caller, client: client.map(String::from), wrote: true }));
            note_agent_change(records, items_before.as_ref(), items_after.as_ref(), &(caller, client.map(String::from)));
        });
        if let Err(error) = noted {
            // The change is made; the question about its host then lacks a line, which the user has to know.
            crate::error_log::note_error("could not note who wrote an address", error.as_ref());
        }
    }
    written
}

/// The collections a write tool names in its arguments.
pub(crate) fn collections_in(args: &serde_json::Value) -> BTreeSet<String> {
    let named = ["path", "from", "to", "to_parent", "collection", "update"].iter().filter_map(|key| args[key].as_str());
    // `save_requests` names many places.
    let listed = args["requests"].as_array().into_iter().flatten().map(|item| &item["path"]).chain(args["folders"].as_array().into_iter().flatten().map(|item| item.get("path").unwrap_or(item)));
    named.chain(listed.filter_map(serde_json::Value::as_str)).filter_map(|text| ItemPath::parse(text).ok()).map(|path| path.collection().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::{AgentHost, AgentHosts, hash};
    use crate::caller_policy::Caller;

    #[test]
    fn a_try_never_hides_who_wrote_the_address() {
        let host = |caller, wrote| AgentHost { hash: hash("API.test:443"), caller, client: None, wrote };
        let mut hosts = AgentHosts::default();
        hosts.add(host(Caller::Mcp, false));
        assert!(hosts.tried("api.test:443") && hosts.writer("api.test:443").is_none());
        hosts.add(host(Caller::Chat, true));
        hosts.add(host(Caller::Mcp, false));
        assert_eq!(hosts.writer("api.test").as_deref(), Some("AI chat"), "a host without a port is either default one");
        assert!(hosts.writer("api.test:8443").is_none() && hosts.writer("[::1]").is_none());
    }
}
