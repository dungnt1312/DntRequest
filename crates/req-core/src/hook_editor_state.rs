//! What an open editor tab has to know about hooks: which of its texts are the user's own and may run unsaved, which
//! wait, and what runs around the request in which order. Read from the files and the vault at one moment; the texts in
//! the tab come from the caller. It approves nothing.

use crate::approvals_inbox_captures::has_store;
use crate::hook_approvals::{HookApprovals, is_same_script};
use crate::hook_chain::folders;
use crate::hook_review::ShownHook;
use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::request_hooks::{HookPlace, HookSlot, Hooks, is_no_script, skip_text};
use crate::request_model::RequestDoc;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::Result;

pub const SLOTS: [HookSlot; 3] = [HookSlot::Before, HookSlot::After, HookSlot::Skip];

/// The scripts of one item, and the inherited ones it leaves out if it is a request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HookTexts {
    pub hooks: Hooks,
    pub skip: Vec<String>,
}

impl HookTexts {
    pub fn of(doc: &RequestDoc) -> Self {
        Self { hooks: doc.hooks.clone(), skip: doc.skip_inherited.clone() }
    }

    /// As a yes is to it.
    pub fn text(&self, slot: HookSlot) -> String {
        if slot == HookSlot::Skip { skip_text(&self.skip) } else { self.hooks.script(slot).to_string() }
    }

    fn is_same(&self, other: &Self, slot: HookSlot) -> bool {
        is_same_script(&self.text(slot), &other.text(slot))
    }

    pub fn is_same_everywhere(&self, other: &Self) -> bool {
        self.hooks.imported == other.hooks.imported && SLOTS.iter().all(|slot| self.is_same(other, *slot))
    }

    /// `self` after typing. A text that differs only in what the editor does to line ends is as it was, so that opening a
    /// file is no edit.
    pub fn edited(&self, before: &str, after: &str, skip: &[String]) -> Self {
        let typed = Self { hooks: Hooks { before: before.into(), after: after.into(), ..Default::default() }, skip: skip.to_vec() };
        let kept = |slot| if self.is_same(&typed, slot) { self } else { &typed };
        Self { hooks: Hooks { before: kept(HookSlot::Before).hooks.before.clone(), after: kept(HookSlot::After).hooks.after.clone(), imported: self.hooks.imported.clone() }, skip: kept(HookSlot::Skip).skip.clone() }
    }

    pub fn skips(&self, place: &HookPlace) -> bool {
        self.skip.iter().any(|name| fold(name.trim()) == place.skip_name())
    }

    pub fn set_skipped(&mut self, place: &HookPlace, skipped: bool) {
        self.skip.retain(|name| fold(name.trim()) != place.skip_name());
        if skipped {
            self.skip.push(place.skip_name());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// By the user, or in use by the setting "Agent approvals".
    Approved,
    /// Nothing is sent before the user has approved it.
    Waiting,
    Skipped,
    /// Typed by the user and not saved yet.
    Typed,
}

/// One hook around the request.
#[derive(Clone, Debug, PartialEq)]
pub struct RunsRow {
    pub place: HookPlace,
    pub state: RunState,
    /// The folder it is inherited from; `None` = the item's own.
    pub from: Option<ItemPath>,
}

pub struct KnownHooks {
    approvals: HookApprovals,
    /// Whose texts the tab has, and whether that is a request. `None` = a request without a place in a collection.
    item: Option<(ItemPath, bool)>,
    /// The outermost folder first, without the item itself.
    inherited: Vec<(ItemPath, Hooks)>,
    in_file: HookTexts,
}

impl KnownHooks {
    /// Of a request that is saved nowhere, or outside a collection: nothing is approved.
    pub fn of_no_file() -> Self {
        Self { approvals: HookApprovals::default(), item: None, inherited: Vec::new(), in_file: HookTexts::default() }
    }

    pub fn of_request(ws: &Workspace, path: &ItemPath) -> Result<Self> {
        if path.parent().is_none() {
            return Ok(Self::of_no_file());
        }
        Self::read(ws, path, true, HookTexts::of(&ws.read_request(path)?))
    }

    /// `folder` may be the collection itself.
    pub fn of_folder(ws: &Workspace, folder: &ItemPath) -> Result<Self> {
        Self::read(ws, folder, false, HookTexts { hooks: ws.read_folder_settings(folder)?.hooks, skip: Vec::new() })
    }

    fn read(ws: &Workspace, item: &ItemPath, is_request: bool, in_file: HookTexts) -> Result<Self> {
        let above = if item.parent().is_some() { folders(item.collection(), Some(item))? } else { Vec::new() };
        let inherited = above.into_iter().map(|folder| Ok((folder.clone(), ws.read_folder_settings(&folder)?.hooks))).collect::<Result<_>>()?;
        Ok(Self { approvals: approvals_of(ws, item.collection())?, item: Some((item.clone(), is_request)), inherited, in_file })
    }

    /// With the approvals of the real workspace, for files read from a copy that has none.
    pub(crate) fn approved_in(self, vault: &Workspace, collection: &str) -> Result<Self> {
        let approvals = if vault.root().join(collection).is_dir() { approvals_of(vault, collection)? } else { HookApprovals::default() };
        Ok(Self { approvals: approvals.for_staged(Some((vault, collection))), ..self })
    }

    /// The switch "Show output to agents" of the item's own script: its position; `None` = the text in the file is no
    /// script that may run, so there is none.
    pub fn shows_to_agents(&self, slot: HookSlot) -> Option<bool> {
        let (place, text) = (self.own_place(slot).filter(|_| slot != HookSlot::Skip)?, self.in_file.text(slot));
        (!is_no_script(&text) && self.approvals.stops(&place, &text).is_none()).then(|| self.approvals.shows_to_agents(&place, &text))
    }

    pub fn in_file(&self) -> &HookTexts {
        &self.in_file
    }

    fn own_place(&self, slot: HookSlot) -> Option<HookPlace> {
        self.item.as_ref().map(|(item, is_request)| if *is_request { HookPlace::request(item, slot) } else { HookPlace::folder(item, slot) })
    }

    /// Whether the user made `now` out of `start`, what the tab was filled with, by typing in it. Only then may it run
    /// without a look at the approvals. Text that is as it came is never the user's by that: the vault knows it or not.
    fn is_typed(&self, slot: HookSlot, start: &HookTexts, now: &HookTexts) -> bool {
        let before = start.text(slot);
        let users_start = self.own_place(slot).map_or_else(|| is_no_script(&before), |place| self.approvals.is_users_start(&place, &before));
        users_start && !start.is_same(now, slot)
    }

    /// For `SendContext::unconfirmed_hooks`: every slot whose text is not certainly the user's own.
    pub fn unconfirmed(&self, start: &HookTexts, now: &HookTexts) -> Vec<HookSlot> {
        SLOTS.into_iter().filter(|slot| !self.is_typed(*slot, start, now)).collect()
    }

    fn waits(&self, slot: HookSlot, text: &str) -> bool {
        self.own_place(slot).map_or(!is_no_script(text), |place| self.approvals.stops(&place, text).is_some())
    }

    /// What the user has to look at before the item can be used, as it is in the files. `now`: which inherited ones the
    /// tab leaves out.
    pub fn waiting(&self, now: &HookTexts) -> Vec<ShownHook> {
        let Some((item, is_request)) = &self.item else { return Vec::new() };
        let own = SLOTS.into_iter().filter(|slot| *is_request || *slot != HookSlot::Skip).filter_map(|slot| {
            let waiting = self.approvals.stops(&self.own_place(slot)?, &self.in_file.text(slot))?;
            Some(ShownHook { item: item.clone(), waiting })
        });
        let inherited = self.inherited.iter().flat_map(|(folder, hooks)| {
            [HookSlot::Before, HookSlot::After].into_iter().filter_map(move |slot| {
                let place = HookPlace::folder(folder, slot);
                let waiting = self.approvals.stops(&place, hooks.script(slot)).filter(|_| !now.skips(&place))?;
                Some(ShownHook { item: folder.clone(), waiting })
            })
        });
        inherited.chain(own).collect()
    }

    /// Slots whose text in the tab waits, but is not what the file has: only a saved text can be reviewed.
    pub fn to_save_first(&self, start: &HookTexts, now: &HookTexts) -> Vec<HookSlot> {
        let unsaved = |slot: &HookSlot| !now.is_same(&self.in_file, *slot) && !self.is_typed(*slot, start, now) && self.waits(*slot, &now.text(*slot));
        SLOTS.into_iter().filter(unsaved).collect()
    }

    /// Every hook around the item in the order they run.
    pub fn runs_here(&self, start: &HookTexts, now: &HookTexts) -> Vec<RunsRow> {
        let inherited = |slot: HookSlot| {
            self.inherited.iter().filter_map(move |(folder, hooks)| {
                let place = HookPlace::folder(folder, slot);
                let waits = self.approvals.stops(&place, hooks.script(slot)).is_some();
                let state = match waits {
                    _ if is_no_script(hooks.script(slot)) && !waits => return None,
                    _ if now.skips(&place) => RunState::Skipped,
                    true => RunState::Waiting,
                    false => RunState::Approved,
                };
                Some(RunsRow { place, state, from: Some(folder.clone()) })
            })
        };
        let own = |slot: HookSlot| {
            let text = now.text(slot);
            let state = match (self.waits(slot, &text), self.is_typed(slot, start, now)) {
                (_, true) | (false, _) if is_no_script(&text) => return None,
                (false, _) => RunState::Approved,
                (true, true) => RunState::Typed,
                (true, false) => RunState::Waiting,
            };
            Some(RunsRow { place: self.own_place(slot)?, state, from: None })
        };
        let before = inherited(HookSlot::Before).chain(own(HookSlot::Before));
        let after: Vec<RunsRow> = inherited(HookSlot::After).chain(own(HookSlot::After)).collect();
        before.chain(after.into_iter().rev()).collect()
    }
}

/// Without a store nothing is approved, and opening one would make its file. The setting counts there too.
pub(crate) fn approvals_of(ws: &Workspace, collection: &str) -> Result<HookApprovals> {
    if has_store(ws, collection)? { Ok(HookApprovals::of(&TrustedCollection::open(ws, collection)?)) } else { Ok(HookApprovals::of_new_collection(ws)) }
}
