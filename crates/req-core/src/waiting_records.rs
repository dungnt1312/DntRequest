//! What is known about a request with captures, or a value panel, that may wait for the user one day: what it was when the
//! user said yes, and what an agent did to it since. Written by the code that stores the yes and by the code that
//! runs an agent's change, never on somebody's word; read by `waiting_reason`. Kept with the inbox records.
//! It allows nothing: a yes is a key in the vault, whatever stands here.

use crate::approvals_inbox_records::{Records, edit_records, read_records};
use crate::caller_policy::Caller;
use crate::capture_approvals::captures_content;
use crate::dashboard_panel_store::{PanelRef, list_panels};
use crate::environment_store::Environment;
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::request_destination::{Place, environments_of, places, with_each};
use crate::request_model::RequestDoc;
use crate::secret_mask::SecretSet;
use crate::value_panel_approvals::panel_content;
use crate::workspace_store::Workspace;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Past this many, what happened to an item that is not among them is not known.
const MAX_NOTES: usize = 3000;
/// Agents named for one item.
const MAX_NAMED: usize = 4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SeenPlace {
    /// Folded; `None` = without one.
    environment: Option<String>,
    /// As the user may read it.
    shown: String,
    /// Hash of all of it, since a secret may be the address.
    key: String,
}

/// One item as it is at some moment, without anything secret.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    /// Hash of what is sent and kept, not of where it goes.
    content: String,
    places: Vec<SeenPlace>,
}

/// An address that is another one than before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MovedAddress {
    /// `None` = nothing went anywhere with this environment.
    pub from: Option<String>,
    pub to: String,
    pub environment: Option<String>,
}

/// What agents did to an item since the user's last yes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Touch {
    /// Each once, the last one at the end.
    pub by: Vec<(Caller, Option<String>)>,
    /// The item, or its first capture, is theirs.
    pub new: bool,
    pub changed: bool,
    pub moved: Option<MovedAddress>,
    content: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Note {
    /// As the user last said yes to it.
    confirmed: Option<Snapshot>,
    touch: Option<Touch>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WaitingNotes {
    /// By `request_id` or `panel_id`.
    notes: BTreeMap<String, Note>,
    /// A touch had no room, so a missing one proves nothing.
    pub more_than_kept: bool,
}

pub(crate) fn request_id(path: &ItemPath) -> String {
    format!("request {}", fold(path.as_str()))
}

pub(crate) fn panel_id(id: &PanelRef) -> String {
    format!("panel {}/{}", fold(&id.collection), fold(&id.name))
}

impl Snapshot {
    pub fn new(content: String, places: &[Place], mask: &SecretSet) -> Self {
        let seen = |place: &Place| {
            // Plain texts: this cannot fail.
            let text = serde_json::to_vec(&place.key).unwrap_or_default();
            let key = Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect();
            SeenPlace { environment: place.environment.as_deref().map(fold), shown: mask.mask(&place.shown), key }
        };
        Self { content, places: places.iter().filter(|place| place.key.known).map(seen).collect() }
    }

    /// The first address that is not the one of `before`.
    fn moved_since(&self, before: &Self) -> Option<MovedAddress> {
        self.places.iter().find_map(|now| {
            let old = before.places.iter().find(|old| old.environment == now.environment);
            old.is_none_or(|old| old.key != now.key).then(|| MovedAddress { from: old.map(|old| old.shown.clone()), to: now.shown.clone(), environment: now.environment.clone() })
        })
    }
}

/// How an item differs from what the user said yes to, when no agent is known to have done it.
pub(crate) struct Difference {
    pub changed: bool,
    pub moved: Option<MovedAddress>,
}

impl WaitingNotes {
    /// What agents did to the item. Found by its content too, as the user may have renamed or copied it since.
    pub fn touch(&self, id: &str, now: &Snapshot) -> Option<&Touch> {
        let own = self.notes.get(id).and_then(|note| note.touch.as_ref());
        own.or_else(|| self.notes.values().filter_map(|note| note.touch.as_ref()).find(|touch| touch.content == now.content))
    }

    /// `None` = no yes is on record, or it was to exactly this.
    pub fn difference(&self, id: &str, now: &Snapshot) -> Option<Difference> {
        let confirmed = self.notes.get(id)?.confirmed.as_ref()?;
        let difference = Difference { changed: confirmed.content != now.content, moved: now.moved_since(confirmed) };
        (difference.changed || difference.moved.is_some()).then_some(difference)
    }

    pub fn has_yes(&self, id: &str) -> bool {
        self.notes.get(id).is_some_and(|note| note.confirmed.is_some())
    }

    fn confirm(&mut self, id: String, now: Snapshot) {
        // One yes that is not noted costs a "reason unknown" some day, so a full list takes no more of them.
        if self.notes.contains_key(&id) || self.notes.len() < MAX_NOTES {
            self.notes.insert(id, Note { confirmed: Some(now), touch: None });
        }
    }

    /// `before` = `None`: an agent made it.
    fn note_touch(&mut self, id: &str, before: Option<&Snapshot>, now: &Snapshot, by: (Caller, Option<String>)) {
        let note = self.notes.entry(id.to_string()).or_default();
        if note.confirmed.as_ref() == Some(now) {
            // Back to what the user said yes to.
            note.touch = None;
            return;
        }
        let touch = note.touch.get_or_insert_with(Touch::default);
        touch.by.retain(|known| *known != by);
        touch.by.push(by);
        touch.by.drain(..touch.by.len().saturating_sub(MAX_NAMED));
        touch.content = now.content.clone();
        let Some(before) = before else {
            touch.new = true;
            return;
        };
        touch.changed |= before.content != now.content;
        if let Some(moved) = now.moved_since(before) {
            // Two moves are one from the first address to the last.
            let first = touch.moved.take().filter(|earlier| earlier.environment == moved.environment);
            touch.moved = Some(MovedAddress { from: first.map_or(moved.from, |first| first.from), ..moved });
        }
    }

    /// Compares all items an agent's change could reach.
    fn compare(&mut self, before: &Snapshots, after: &Snapshots, by: &(Caller, Option<String>)) {
        let mut gone: Vec<(&String, &Snapshot)> = before.iter().filter(|(id, _)| !after.contains_key(*id)).collect();
        for (id, now) in after {
            let known = before.get(id).or_else(|| {
                // Renamed or moved: what is known goes along.
                let at = gone.iter().position(|(_, old)| old.content == now.content)?;
                let (old_id, old) = gone.remove(at);
                if let Some(note) = self.notes.remove(old_id) {
                    self.notes.insert(id.clone(), note);
                }
                Some(old)
            });
            if known != Some(now) {
                self.note_touch(id, known, now, by.clone());
            }
        }
        self.make_room();
    }

    fn make_room(&mut self) {
        while self.notes.len() > MAX_NOTES {
            let plain = self.notes.iter().find(|(_, note)| note.touch.is_none()).map(|(id, _)| id.clone());
            self.more_than_kept |= plain.is_none();
            let Some(id) = plain.or_else(|| self.notes.keys().next().cloned()) else { return };
            self.notes.remove(&id);
        }
    }
}

pub(crate) type Snapshots = BTreeMap<String, Snapshot>;

/// `None` = it has no capture that would ever wait. `environments`: all of the collection.
pub(crate) fn request_snapshot(ws: &Workspace, path: &ItemPath, doc: &RequestDoc, environments: &[Environment], mask: &SecretSet) -> Result<Option<Snapshot>> {
    let inherited = Inherited::of_request(ws, path)?;
    let sent = inherited.apply(doc);
    let places: Vec<Place> = places(&sent, &inherited, with_each(environments)).into_iter().map(Place::of_server).collect();
    Ok(captures_content(doc, &sent, &places).map(|content| Snapshot::new(content, &places, mask)))
}

/// Everything in `collections` that may wait for the user.
pub(crate) fn snapshots_of(ws: &Workspace, collections: &BTreeSet<String>, mask: &SecretSet) -> Snapshots {
    let mut found = Snapshots::new();
    for collection in collections {
        // What cannot be read is not sent; a new collection has nothing yet.
        let Ok(paths) = ItemPath::parse(collection).and_then(|path| ws.request_paths_in(&path)) else { continue };
        let docs: Vec<_> = paths.into_iter().filter_map(|path| ws.read_request(&path).ok().filter(|doc| !doc.captures.is_empty()).map(|doc| (path, doc))).collect();
        let environments = if docs.is_empty() { Vec::new() } else { environments_of(ws, collection).unwrap_or_default() };
        found.extend(docs.iter().filter_map(|(path, doc)| Some((request_id(path), request_snapshot(ws, path, doc, &environments, mask).ok()??))));
    }
    // A panel may name a request of another collection.
    for (id, panel) in list_panels(ws).unwrap_or_default() {
        if let Some((content, places)) = panel.ok().and_then(|panel| panel_content(ws, &panel)) {
            found.insert(panel_id(&id), Snapshot::new(content, &places, mask));
        }
    }
    found
}

/// Into the records of the change that led from `before` to `after`; `None` = one of them is not known, so that
/// from now on nobody can tell what agents did.
pub(crate) fn note_agent_change(records: &mut Records, before: Option<&Snapshots>, after: Option<&Snapshots>, by: &(Caller, Option<String>)) {
    match (before, after) {
        (Some(before), Some(after)) => records.waiting.compare(before, after, by),
        _ => records.waiting.more_than_kept = true,
    }
}

/// The user said yes to these as they are now. A note that cannot be written costs the reason, not the yes, so
/// this never fails.
pub(crate) fn note_confirmed(ws: &Workspace, items: Vec<(String, Snapshot)>) {
    let known = |notes: &WaitingNotes| items.iter().all(|(id, now)| notes.notes.get(id).is_some_and(|note| note.touch.is_none() && note.confirmed.as_ref() == Some(now)));
    if items.is_empty() || read_records(ws).is_ok_and(|records| known(&records.waiting)) {
        return;
    }
    if let Err(error) = edit_records(ws, |records| items.into_iter().for_each(|(id, now)| records.waiting.confirm(id, now))) {
        crate::error_log::note_error("could not note what was confirmed", error.as_ref());
    }
}

/// The user removed the panel, or with `to` renamed it.
pub(crate) fn note_panel_gone(ws: &Workspace, id: &PanelRef, to: Option<&PanelRef>) {
    let old = panel_id(id);
    if !read_records(ws).is_ok_and(|records| records.waiting.notes.contains_key(&old)) {
        return;
    }
    let edited = edit_records(ws, |records| {
        if let (Some(note), Some(to)) = (records.waiting.notes.remove(&old), to) {
            records.waiting.notes.insert(panel_id(to), note);
        }
    });
    if let Err(error) = edited {
        crate::error_log::note_error("could not note that a panel is gone", error.as_ref());
    }
}
