//! The hooks around one send in the order they run, and those that must not run yet. Read once per send: the text that
//! was compared with the user's yes is the text that runs.

use crate::caller_policy::Caller;
use crate::folder_settings::Inherited;
use crate::hook_approvals::{HookApprovals, WaitingHook};
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::request_hooks::{HookPlace, HookSlot, is_no_script, skip_text};
use crate::request_model::RequestDoc;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::Result;

/// A script the user has approved, or the setting "Agent approvals" lets run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedHook {
    pub place: HookPlace,
    pub script: String,
    /// The user lets agents read its output.
    pub show_to_agents: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HookChain {
    /// The outermost folder first.
    pub before: Vec<PlannedHook>,
    /// The request first.
    pub after: Vec<PlannedHook>,
    /// Inherited ones the request leaves out.
    pub skipped: Vec<HookPlace>,
    /// With one of these the request is not sent.
    pub waiting: Vec<WaitingHook>,
}

/// What a chain is made of besides the vault.
pub(crate) struct ChainOf<'a> {
    /// `None` = not saved: a request of its own scripts it cannot have, those of its collection it runs.
    pub path: Option<&'a ItemPath>,
    pub collection: &'a str,
    pub doc: &'a RequestDoc,
    pub inherited: &'a Inherited,
    pub caller: Caller,
    /// See `SendContext::unconfirmed_hooks`.
    pub unconfirmed: Option<&'a [HookSlot]>,
}

/// The collection, then each folder down to the one `path` lies in.
pub(crate) fn folders(collection: &str, path: Option<&ItemPath>) -> Result<Vec<ItemPath>> {
    let mut found: Vec<ItemPath> = std::iter::successors(path.and_then(ItemPath::parent), ItemPath::parent).collect();
    if found.is_empty() {
        found.push(ItemPath::parse(collection)?);
    }
    found.reverse();
    Ok(found)
}

impl ChainOf<'_> {
    /// Scripts typed in the user's own tab and not saved yet are the user's.
    fn typed_by_user(&self, slot: HookSlot) -> bool {
        self.caller == Caller::User && self.unconfirmed.is_some_and(|waiting| !waiting.contains(&slot))
    }

    pub fn build(&self, approvals: &HookApprovals) -> Result<HookChain> {
        let mut chain = HookChain::default();
        let skip_list = skip_text(&self.doc.skip_inherited);
        if let Some(path) = self.path {
            let place = HookPlace::request(path, HookSlot::Skip);
            chain.waiting.extend(approvals.stops(&place, &skip_list).filter(|_| !self.typed_by_user(HookSlot::Skip)));
        }
        let skips = |place: &HookPlace| self.path.is_some() && self.doc.skip_inherited.iter().any(|name| fold(name.trim()) == place.skip_name());
        for slot in [HookSlot::Before, HookSlot::After] {
            let mut planned = Vec::new();
            for folder in folders(self.collection, self.path)? {
                let place = HookPlace::folder(&folder, slot);
                let own = self.inherited.hooks.iter().find(|hooks| same_name(&hooks.folder, folder.as_str()));
                let script = own.map_or("", |hooks| hooks.value.script(slot));
                if skips(&place) {
                    chain.skipped.extend((!is_no_script(script)).then_some(place));
                    continue;
                }
                // Also without a script: an approved one that is gone waits.
                match approvals.stops(&place, script) {
                    Some(waiting) => chain.waiting.push(waiting),
                    None if is_no_script(script) => {}
                    None => planned.push(PlannedHook { show_to_agents: approvals.shows_to_agents(&place, script), place, script: script.to_string() }),
                }
            }
            if let Some(path) = self.path {
                let (place, script) = (HookPlace::request(path, slot), self.doc.hooks.script(slot));
                match approvals.stops(&place, script).filter(|_| !self.typed_by_user(slot)) {
                    Some(waiting) => chain.waiting.push(waiting),
                    None if is_no_script(script) => {}
                    None => planned.push(PlannedHook { show_to_agents: approvals.shows_to_agents(&place, script), place, script: script.to_string() }),
                }
            }
            match slot {
                HookSlot::Before => chain.before = planned,
                _ => chain.after = planned.into_iter().rev().collect(),
            }
        }
        Ok(chain)
    }
}

impl HookChain {
    pub fn is_empty(&self) -> bool {
        self.before.is_empty() && self.after.is_empty() && self.waiting.is_empty()
    }

    /// In the order they run, for a question; also those that wait, since the user is asked about a plan.
    pub(crate) fn names(&self) -> Vec<String> {
        let ready = self.before.iter().chain(&self.after).map(|hook| hook.place.to_string());
        let waiting = self.waiting.iter().filter(|hook| hook.place.slot() != HookSlot::Skip).map(|hook| format!("{} (waits for your review)", hook.place));
        ready.chain(waiting).collect()
    }
}

/// The hooks around the saved request at `path`; `doc` is its text.
pub fn hooks_of_request(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<HookChain> {
    if path.parent().is_none() {
        return Ok(HookChain::default());
    }
    let approvals = HookApprovals::of(&TrustedCollection::open(ws, path.collection())?);
    ChainOf { path: Some(path), collection: path.collection(), doc, inherited: &Inherited::of_request(ws, path)?, caller: Caller::Chat, unconfirmed: None }.build(&approvals)
}