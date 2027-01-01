//! Which hook scripts may run. A script is text in a workspace file, so an agent, a pull or a copied folder can bring
//! one. It runs only when the vault holds the user's yes to exactly this text at exactly this place of this
//! collection. A script that was approved and is gone waits as well: without it a request may leave unsigned.
//! Every function that gives a yes is for the UI; no tool, file, import or undo reaches one.

use crate::agent_approval_defaults::{ApprovalDefaults, ApprovalPlace, Revoked, forget_revoked};
use crate::agent_written_scripts::is_by_agent;
use crate::collection_environment_store::CollectionEnvironments;
use crate::folder_settings::FolderSettings;
use crate::hook_write_approvals::{ConfirmedWrites, EndedEnvironments};
use crate::item_path::ItemPath;
use crate::request_hooks::{HookPlace, HookSlot, is_no_script, skip_text};
use crate::script_review_text::is_too_long;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::BTreeMap;

const VERSION: &str = "req-studio-hook-1";

/// Part of the vault.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ApprovedHook {
    hash: String,
    /// For the comparison the user is shown when it changes.
    pub text: String,
    /// Agents may read the output of this text at this place (`hook_switched_output`). Another text starts without it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    show_to_agents: bool,
}

/// By `HookPlace::key`.
pub(crate) type ApprovedHooks = BTreeMap<String, ApprovedHook>;

/// Git changes line ends by itself, and JavaScript reads both the same.
pub(crate) fn same_line_ends(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") { text.replace("\r\n", "\n").into() } else { text.into() }
}

/// Blank texts are all no script, so changing one into another is no edit.
pub(crate) fn is_same_script(a: &str, b: &str) -> bool {
    same_line_ends(a) == same_line_ends(b) || (is_no_script(a) && is_no_script(b))
}

pub(crate) fn hash_of(collection_id: &str, key: &str, text: &str) -> String {
    sha256_of(&[VERSION, collection_id, key, text])
}

/// Each part with its length in front, so that no text can move from one part to the next.
pub(crate) fn sha256_of(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookReason {
    /// Nobody has said yes to a script at this place.
    New,
    Changed,
    /// The approved script is not in the file any more.
    Removed,
    /// The request skips other inherited hooks than those the user has seen.
    SkipChanged,
}

/// A text that must not run, or be missing, before the user has looked at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingHook {
    pub place: HookPlace,
    pub reason: HookReason,
    pub approved: Option<String>,
    pub now: String,
}

/// The yeses of one collection, as they were when the send began.
#[derive(Clone, Default)]
pub(crate) struct HookApprovals {
    pub collection_id: String,
    pub approved: ApprovedHooks,
    /// See `hook_write_approvals`.
    pub writes: ConfirmedWrites,
    pub ended_environments: EndedEnvironments,
    /// See `stops`.
    pub defaults: ApprovalDefaults,
    /// The texts asked about come from the review copy of the chat: then the setting is for those only that this workspace and
    /// collection have as well, since a staged script is not applied yet.
    staged_over: Option<(Workspace, String)>,
    /// See `agent_written_scripts`.
    agent_scripts: Vec<String>,
    /// Where the user revoked a script or a write; changed with the yes to one.
    revoked: Vec<Revoked>,
}

impl HookApprovals {
    pub fn of(trusted: &TrustedCollection) -> Self {
        Self { collection_id: trusted.id().to_string(), approved: trusted.approved_hooks().clone(), writes: trusted.confirmed_hook_writes().clone(), ended_environments: trusted.ended_environments().clone(), defaults: trusted.approval_defaults(), agent_scripts: trusted.agent_scripts().to_vec(), ..Default::default() }
    }

    /// Of a collection that has no vault yet: no yes, but the setting counts.
    pub fn of_new_collection(ws: &Workspace) -> Self {
        Self { defaults: ApprovalDefaults::of_new_collection(ws), ..Default::default() }
    }

    pub fn for_staged(self, real: Option<(&Workspace, &str)>) -> Self {
        Self { staged_over: real.map(|(ws, collection)| (ws.clone(), collection.to_string())), ..self }
    }

    /// `waiting`, unless an agent wrote it and the setting "Agent approvals" lets it through: then it is used without a yes, and
    /// is nobody's yes.
    pub fn stops(&self, place: &HookPlace, now: &str) -> Option<WaitingHook> {
        let waiting = self.waiting(place, now)?;
        let is_applied = || self.staged_over.as_ref().is_none_or(|(ws, collection)| hook_text(ws, collection, place).is_ok_and(|text| is_same_script(&text, now)));
        let used = is_by_agent(&self.agent_scripts, place, now) && self.defaults.let_through(&ApprovalPlace::hook(place)) && !is_too_long(now) && is_applied();
        (!used).then_some(waiting)
    }

    /// `None` = `now` may be used. For a list of skipped hooks `now` is `skip_text`.
    pub fn waiting(&self, place: &HookPlace, now: &str) -> Option<WaitingHook> {
        let (key, now) = (place.key(), same_line_ends(now));
        let approved = self.approved.get(&key);
        let reason = match approved {
            Some(yes) if !is_no_script(&now) && yes.hash == hash_of(&self.collection_id, &key, &now) => return None,
            None if is_no_script(&now) => return None,
            _ if place.slot() == HookSlot::Skip => HookReason::SkipChanged,
            Some(_) if is_no_script(&now) => HookReason::Removed,
            Some(_) => HookReason::Changed,
            None => HookReason::New,
        };
        Some(WaitingHook { place: place.clone(), reason, approved: approved.map(|yes| yes.text.clone()), now: now.into_owned() })
    }

    /// Whether what the user types over `before` is theirs: it was approved or nothing. A script that waits stays
    /// somebody else's, since editing a line of it is not reading the rest.
    pub fn is_users_start(&self, place: &HookPlace, before: &str) -> bool {
        is_no_script(before) || self.waiting(place, before).is_none()
    }

    pub fn approve(&mut self, place: &HookPlace, text: &str) {
        let (key, text) = (place.key(), same_line_ends(text).into_owned());
        // What another script was allowed to write.
        self.writes.remove(&key);
        forget_revoked(&mut self.revoked, &ApprovalPlace::hook(place));
        if is_no_script(&text) {
            self.approved.remove(&key);
        } else {
            let hash = hash_of(&self.collection_id, &key, &text);
            let show_to_agents = self.approved.get(&key).is_some_and(|yes| yes.show_to_agents && yes.hash == hash);
            self.approved.insert(key.clone(), ApprovedHook { hash, text, show_to_agents });
        }
    }

    pub(crate) fn revoked_mut(&mut self) -> &mut Vec<Revoked> {
        &mut self.revoked
    }

    /// Whether the user lets agents read what exactly this script prints.
    pub fn shows_to_agents(&self, place: &HookPlace, now: &str) -> bool {
        !is_no_script(now) && self.waiting(place, now).is_none() && self.approved.get(&place.key()).is_some_and(|yes| yes.show_to_agents)
    }
}

/// The user turned the switch "Show output to agents" of the script `text_shown` at `place`. For the UI only: no
/// tool, file, import or undo reaches it.
pub fn show_output_to_agents(ws: &Workspace, collection: &str, place: &HookPlace, text_shown: &str, on: bool) -> Result<()> {
    ensure!(place.slot() != HookSlot::Skip && !is_no_script(text_shown), "{place} has no script");
    let environments = CollectionEnvironments::open(ws, collection)?.list()?;
    let done = change(ws, collection, |approvals| {
        // In use by the setting only: the switch belongs to a yes, and the user gives it with the text before their eyes.
        if on && approvals.waiting(place, text_shown).is_some() && approvals.stops(place, text_shown).is_none() {
            approvals.approve(place, text_shown);
            approvals.confirm_names(place, text_shown, &environments);
        }
        let approved = approvals.waiting(place, text_shown).is_none();
        let yes = approvals.approved.get_mut(&place.key()).filter(|_| approved);
        yes.map(|yes| yes.show_to_agents = on).is_some()
    })?;
    ensure!(done, "{place} is not the script you approved, so nothing was changed. Save or review it first.");
    Ok(())
}

/// What waits at `place` when its text is `text`.
pub fn waiting_hook(ws: &Workspace, collection: &str, place: &HookPlace, text: &str) -> Result<Option<WaitingHook>> {
    Ok(HookApprovals::of(&TrustedCollection::open(ws, collection)?).waiting(place, text))
}

/// The text at `place` in its file now.
pub fn hook_text(ws: &Workspace, collection: &str, place: &HookPlace) -> Result<String> {
    let path = ItemPath::parse(&if place.path().is_empty() { collection.to_string() } else { format!("{collection}/{}", place.path()) })?;
    if !place.is_request() {
        // A folder that is gone has no script; nor has one without settings.
        let there = ws.folder(&path)?.is_dir();
        let settings = if there { ws.read_folder_settings(&path)? } else { FolderSettings::default() };
        return Ok(settings.hooks.script(place.slot()).to_string());
    }
    if !ws.request_file(&path)?.is_file() {
        return Ok(String::new());
    }
    let doc = ws.read_request(&path)?;
    Ok(if place.slot() == HookSlot::Skip { skip_text(&doc.skip_inherited) } else { doc.hooks.script(place.slot()).to_string() })
}

/// Reads and writes in one step, so that two answers at once are both kept.
pub(crate) fn change<T>(ws: &Workspace, collection: &str, edit: impl FnOnce(&mut HookApprovals) -> T) -> Result<T> {
    let trusted = TrustedCollection::open(ws, collection)?;
    let mut done = None;
    trusted.update(|data| {
        let mut approvals = HookApprovals { collection_id: trusted.id().to_string(), approved: std::mem::take(&mut data.approved_hooks), writes: std::mem::take(&mut data.confirmed_hook_writes), ended_environments: data.ended_environments.clone(), defaults: trusted.approval_defaults(), agent_scripts: data.agent_scripts.clone(), staged_over: None, revoked: std::mem::take(&mut data.revoked_defaults) };
        done = Some(edit(&mut approvals));
        (data.approved_hooks, data.confirmed_hook_writes, data.revoked_defaults) = (approvals.approved, approvals.writes, approvals.revoked);
    })?;
    bump_change_counter();
    done.ok_or_else(|| anyhow::anyhow!("the answer was not stored"))
}

/// The user looked at `text_shown` (`WaitingHook::now`) at `place` and said yes. Without a text this accepts that the
/// approved one is gone. The one way to a yes for something the user has not typed.
pub fn approve_hook(ws: &Workspace, collection: &str, place: &HookPlace, text_shown: &str) -> Result<()> {
    let now = hook_text(ws, collection, place)?;
    let both_gone = is_no_script(&now) && is_no_script(text_shown);
    ensure!(both_gone || same_line_ends(&now) == same_line_ends(text_shown), "{place} is not what was shown here any more, so nothing was approved. Look at it again.");
    let environments = CollectionEnvironments::open(ws, collection)?.list()?;
    change(ws, collection, |approvals| {
        approvals.approve(place, text_shown);
        approvals.confirm_names(place, text_shown, &environments);
    })
}

/// The user typed `after` where `before` stood, in the app, and saved it. Their own text needs no second yes; but one
/// that waited goes on waiting.
pub fn hooks_saved_by_user(ws: &Workspace, collection: &str, place: &HookPlace, before: &str, after: &str) -> Result<()> {
    if is_same_script(before, after) {
        return Ok(());
    }
    let environments = CollectionEnvironments::open(ws, collection)?.list()?;
    change(ws, collection, |approvals| {
        if approvals.is_users_start(place, before) {
            approvals.approve(place, after);
            approvals.confirm_names(place, after, &environments);
        }
    })
}
