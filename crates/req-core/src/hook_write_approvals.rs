//! Which variables a hook may write. The first write of a name by a script waits for the user, once per environment: the
//! value goes to a place that the user's other requests take theirs from. A yes is to this script at this place, so another
//! text needs a new one. Whoever approves a script says yes to the names that stand in it as plain text; a name that is
//! made while it runs waits. For the UI only; no tool calls what gives a yes.

use crate::agent_approval_defaults::{ApprovalPlace, forget_revoked};
use crate::approvals_inbox_captures::has_store;
use crate::approvals_inbox_records::{HookWrite, Noted, Records, edit_records};
use crate::collection_environment_store::CollectionEnvironments;
use crate::hook_approvals::{HookApprovals, change, hash_of, hook_text, same_line_ends, sha256_of};
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::request_hooks::HookPlace;
use crate::shown_text::one_line;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Result, ensure};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

const VERSION: &str = "req-studio-hook-write-1";

/// Part of the vault: by `HookPlace::key`, a hash of the script, the environment and the name of each confirmed write.
pub(crate) type ConfirmedWrites = BTreeMap<String, BTreeSet<String>>;

/// See `VaultData::ended_environments`.
pub(crate) type EndedEnvironments = BTreeMap<String, u32>;

/// The names `script` writes, as far as they stand in it: `vars.set("session", ...)`. Each once, in order.
pub fn names_written(script: &str) -> Vec<String> {
    static CALL: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"\bvars\s*\.\s*set\s*\(\s*(?:"([\w.$-]{1,64})"|'([\w.$-]{1,64})'|`([\w.$-]{1,64})`)\s*,"#).ok());
    let mut names: Vec<String> = Vec::new();
    for found in CALL.iter().flat_map(|call| call.captures_iter(script)) {
        let name = found.iter().skip(1).flatten().map(|name| name.as_str().to_string()).next();
        names.extend(name.filter(|name| !names.contains(name)));
    }
    names
}

impl HookApprovals {
    /// `script`: `hash_of` the text at its place.
    fn write_key(&self, script: &str, environment: &str, name: &str) -> String {
        let environment = fold(environment);
        match self.ended_environments.get(&environment) {
            None | Some(0) => sha256_of(&[VERSION, script, &environment, name]),
            Some(ended) => sha256_of(&[VERSION, script, &environment, name, &ended.to_string()]),
        }
    }

    pub fn may_write(&self, place: &HookPlace, script: &str, environment: &str, name: &str) -> bool {
        let key = self.write_key(&self.script_hash(place, script), environment, name);
        self.writes.get(&place.key()).is_some_and(|known| known.contains(&key))
    }

    pub(crate) fn forget_revoked_write(&mut self, place: &HookPlace, environment: &str, name: &str) {
        forget_revoked(self.revoked_mut(), &ApprovalPlace::hook_write(place, environment, name));
    }

    fn script_hash(&self, place: &HookPlace, script: &str) -> String {
        hash_of(&self.collection_id, &place.key(), &same_line_ends(script))
    }

    /// The user has just approved `script` at `place`, or typed it.
    pub fn confirm_names(&mut self, place: &HookPlace, script: &str, environments: &[String]) {
        let hash = self.script_hash(place, script);
        let keys: BTreeSet<String> = names_written(script).iter().flat_map(|name| environments.iter().map(|environment| self.write_key(&hash, environment, name))).collect();
        if !keys.is_empty() {
            self.writes.entry(place.key()).or_default().extend(keys);
        }
    }

    /// For the record of a write that waits.
    pub fn write_to_note(&self, collection: &str, place: &HookPlace, script: &str, environment: &str, name: &str) -> HookWrite {
        HookWrite { collection: collection.to_string(), place: place.key(), script: self.script_hash(place, script), environment: environment.to_string(), name: name.to_string() }
    }
}

/// A write that was left out until the user has said yes. Without the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingWrite {
    pub id: u64,
    pub collection: String,
    pub place: HookPlace,
    /// The request, folder or collection that has the hook, spelled as in the tree.
    pub item: ItemPath,
    pub environment: String,
    pub name: String,
    /// The variable is there and would get another value.
    pub replaces: bool,
    /// `hash_of` the script that wanted it.
    script: String,
}

impl WaitingWrite {
    pub(crate) fn script(&self) -> &str {
        &self.script
    }

    /// `collection before writes session`
    pub fn title(&self) -> String {
        one_line(&format!("{} writes {}", self.place, self.name), 300)
    }

    /// 	itle names a folder, but not which request it is.
    pub fn place_text(&self) -> String {
        let place = if self.place.is_request() { self.item.as_str() } else { &self.collection };
        one_line(&format!("{place} · environment {}", self.environment), 300)
    }

    pub fn what_happens(&self) -> String {
        let old = if self.replaces { "The variable has a value already, which would be replaced. " } else { "" };
        format!("A hook made a value and wants to keep it in the secret variable {}. {old}Nothing was stored; after your yes the next send stores it.", self.name)
    }

    /// Whether the script at the place is still the one that wanted it, and its environment is there.
    fn still_counts(&self, ws: &Workspace, approvals: &HookApprovals) -> Result<bool> {
        let text = hook_text(ws, &self.collection, &self.place)?;
        Ok(approvals.script_hash(&self.place, &text) == self.script && CollectionEnvironments::open(ws, &self.collection)?.find(&self.environment)?.is_some())
    }
}

fn approvals_of(ws: &Workspace, collection: &str) -> Result<HookApprovals> {
    Ok(HookApprovals::of(&TrustedCollection::open(ws, collection)?))
}

/// A place is written without regard to case.
fn item_of(ws: &Workspace, collection: &str, place: &HookPlace) -> Result<Option<ItemPath>> {
    let root = ItemPath::parse(collection)?;
    if place.path().is_empty() {
        return Ok(Some(root));
    }
    let found = if place.is_request() { ws.request_paths_in(&root)? } else { ws.folder_paths(&root)? };
    let wanted = fold(&format!("{collection}/{}", place.path()));
    Ok(found.into_iter().find(|item| fold(item.as_str()) == wanted))
}

/// Those on record that still wait, the newest first. One whose script was changed waits no more: the new script asks anew.
pub(crate) fn waiting_writes(ws: &Workspace, records: &Records) -> Vec<Noted<WaitingWrite>> {
    let waiting = |noted: &Noted<HookWrite>| -> Result<Option<WaitingWrite>> {
        let wanted = &noted.what;
        let Some(place) = HookPlace::of_key(&wanted.place).filter(|_| has_store(ws, &wanted.collection).unwrap_or(false)) else { return Ok(None) };
        let approvals = approvals_of(ws, &wanted.collection)?;
        let confirmed = approvals.writes.get(&wanted.place).is_some_and(|known| known.contains(&approvals.write_key(&wanted.script, &wanted.environment, &wanted.name)));
        let Some(item) = item_of(ws, &wanted.collection, &place)? else { return Ok(None) };
        let mut waiting = WaitingWrite { id: noted.id, collection: wanted.collection.clone(), place, item, environment: wanted.environment.clone(), name: wanted.name.clone(), replaces: false, script: wanted.script.clone() };
        if confirmed || !waiting.still_counts(ws, &approvals)? {
            return Ok(None);
        }
        let now = CollectionEnvironments::open(ws, &wanted.collection)?.load(&wanted.environment)?;
        waiting.replaces = now.variables.iter().any(|var| var.key.trim() == wanted.name && !var.value.is_empty());
        Ok(Some(waiting))
    };
    // One that cannot be read is not run either.
    let found = records.hook_writes.iter().rev().filter_map(|noted| Some(Noted { id: noted.id, at_ms: noted.at_ms, times: noted.times, what: waiting(noted).ok()?? }));
    found.collect()
}

/// The user read `shown` and said yes: from now on this script may write this variable in this environment.
pub fn confirm_shown_write(ws: &Workspace, shown: &WaitingWrite) -> Result<()> {
    ensure!(shown.still_counts(ws, &approvals_of(ws, &shown.collection)?)?, "The script of {} is not what it was any more, so nothing was confirmed.", shown.place);
    change(ws, &shown.collection, |approvals| {
        let key = approvals.write_key(&shown.script, &shown.environment, &shown.name);
        approvals.writes.entry(shown.place.key()).or_default().insert(key);
        approvals.forget_revoked_write(&shown.place, &shown.environment, &shown.name);
    })?;
    // Only tidies up: a confirmed one is not listed.
    let same = |noted: &Noted<HookWrite>| same_name(&noted.what.collection, &shown.collection) && noted.what.place == shown.place.key() && noted.what.environment == shown.environment && noted.what.name == shown.name;
    let _ = edit_records(ws, |records| records.hook_writes.retain(|noted| !same(noted)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::names_written;

    #[test]
    fn only_names_that_stand_there_are_found() {
        let script = "vars.set('session', a);\nvars . set( \"user.id\" , b); vars.set(`tok-1`, c); vars.set('session', d)\nmyvars.set('no', 1)\nvars.set('a' + 'b', 2); vars.set(name, 3); vars.set(`x${1}`, 4); vars.get('other')";
        assert_eq!(names_written(script), ["session", "user.id", "tok-1"]);
    }
}
