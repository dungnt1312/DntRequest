//! Which captures may change the secrets of an environment. A capture is a line in a workspace file,
//! so an agent or a copied folder can add one, and the user's own send would then replace a token.
//! One is applied only when the vault holds the user's yes to exactly this source and variable for answers from
//! exactly this scheme, host, port and path (`capture_yes_key`): any change of these, also by a variable or folder setting,
//! makes it wait again. Other edits of the request do not. One from before this rule waits as well.
//! The functions here are for the UI; no tool calls them. Captures "for this run only" change
//! nothing that stays and need no yes.

use crate::agent_approval_defaults::{ApprovalPlace, defaults_of, forget_revoked};
use crate::approvals_inbox_captures::has_store;
use crate::capture_yes_key::{capture_key, content_key, covered_content, has_yes};
use crate::environment_rename::rename_environment;
use crate::environment_store::Environment;
use crate::folder_settings::{FolderSettings, Inherited};
use crate::item_path::ItemPath;
use crate::request_captures::{Capture, CaptureScope};
use crate::request_destination::{Place, environments_of, place_texts, places, with_each};
use crate::request_model::RequestDoc;
use crate::secret_vault::VaultData;
use crate::trusted_collection_store::TrustedCollection;
use crate::value_panel_approvals::KeptPanels;
use crate::waiting_records::{note_confirmed, request_id, request_snapshot};
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result};

/// The oldest ones go; a request that is still in use then asks once more.
const MAX_CONFIRMED: usize = 5000;

/// All of a request that is sent; `doc` has what it inherits written out. A yes to a value panel covers it
/// (`value_panel_approvals`), and one to a capture did up to version 0.4.0.
pub(crate) fn sent_part(doc: &RequestDoc) -> RequestDoc {
    RequestDoc { docs: String::new(), captures: Vec::new(), assertions: Vec::new(), run: Default::default(), hooks: Default::default(), skip_inherited: Vec::new(), ..doc.clone() }
}

/// Hash of what a yes to the captures of `doc` covers, without the servers; `None` = none of them needs one.
pub(crate) fn captures_content(doc: &RequestDoc, sent: &RequestDoc, places: &[Place]) -> Option<String> {
    let mut captures = doc.captures.iter().filter(needs_a_yes).peekable();
    captures.peek()?;
    Some(covered_content(sent, captures, places))
}

/// Whether the vault holds the yes of an older version to each of `waiting`, and none of this one to any of them:
/// then it is the address that was never confirmed.
pub(crate) fn has_older_yes(sent: &RequestDoc, waiting: &[WaitingCapture], places: usize, confirmed: &[String]) -> bool {
    !waiting.is_empty() && waiting.iter().all(|w| w.keys.len() == places && confirmed.contains(&content_key(sent, &w.capture)))
}

fn needs_a_yes(capture: &&Capture) -> bool {
    capture.scope == CaptureScope::Environment && !capture.into.trim().is_empty()
}

/// A capture without a yes for some environment.
pub(crate) struct WaitingCapture {
    pub capture: Capture,
    /// What a yes stores: one key per environment that has none yet.
    pub keys: Vec<String>,
    /// Indexes into the places of the request.
    pub places: Vec<usize>,
}

/// Captures of `doc` without a yes. `sent` is `doc` with what it inherits, `places` where it goes.
pub(crate) fn keys_that_wait(doc: &RequestDoc, sent: &RequestDoc, places: &[Place], confirmed: &[String]) -> Vec<WaitingCapture> {
    let waiting = |capture: &Capture| {
        let missing = places.iter().enumerate().filter(|(_, place)| !has_yes(confirmed, sent, capture, &place.key));
        let (places, keys): (Vec<usize>, Vec<String>) = missing.map(|(at, place)| (at, capture_key(sent, capture, &place.key))).unzip();
        (!keys.is_empty()).then(|| WaitingCapture { capture: capture.clone(), keys, places })
    };
    doc.captures.iter().filter(needs_a_yes).filter_map(waiting).collect()
}

/// Whether captures of the request at `path` are applied without a yes, by the setting "Agent approvals". The functions below
/// go on naming those: a save of the user is no yes to them.
pub fn captures_let_through(ws: &Workspace, path: &ItemPath) -> bool {
    path.parent().is_some() && defaults_of(ws, path.collection()).is_ok_and(|defaults| defaults.let_through(&ApprovalPlace::captures(Some(path))))
}

/// The user has said yes to what the request at `path` captures.
pub(crate) fn forget_revoked_captures(ws: &Workspace, path: &ItemPath) -> Result<()> {
    TrustedCollection::open(ws, path.collection())?.update(|data| forget_revoked(&mut data.revoked_defaults, &ApprovalPlace::captures(Some(path))))
}

/// The captures of the request at `path` that wait for the user. `doc` is the request as saved.
pub fn pending_captures(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<Vec<Capture>> {
    Ok(waiting(ws, path, doc)?.0)
}

/// Where the request goes with the environments its captures wait for, as "https://api.test with dev".
pub fn pending_destinations(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<Vec<String>> {
    let mask = crate::chat_outbound_redaction::workspace_secrets(ws)?;
    Ok(waiting(ws, path, doc)?.1.iter().map(|text| mask.mask(text)).collect())
}

fn waiting(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<(Vec<Capture>, Vec<String>)> {
    if path.parent().is_none() || !doc.captures.iter().any(|c| needs_a_yes(&c)) {
        return Ok(Default::default());
    }
    let inherited = Inherited::of_request(ws, path)?;
    let sent = inherited.apply(doc);
    let trusted = TrustedCollection::open(ws, path.collection())?;
    let places = places(&sent, &inherited, with_each(&environments_of(ws, path.collection())?));
    let found = keys_that_wait(doc, &sent, &places, trusted.confirmed_captures());
    let shown = place_texts(places.iter().enumerate().filter(|(at, _)| found.iter().any(|waiting| waiting.places.contains(at))).map(|(_, place)| place));
    Ok((found.into_iter().map(|waiting| waiting.capture).collect(), shown))
}

fn keys(doc: &RequestDoc, inherited: &Inherited, environments: &[Option<&Environment>], except: &[Capture]) -> Vec<String> {
    let sent = inherited.apply(doc);
    let places = places(&sent, inherited, environments.iter().copied());
    let captures = doc.captures.iter().filter(needs_a_yes).filter(|c| !except.contains(c));
    captures.flat_map(|c| places.iter().map(|place| capture_key(&sent, c, &place.key)).collect::<Vec<_>>()).collect()
}

pub(crate) fn confirm_keys(data: &mut VaultData, keys: Vec<String>) {
    for key in keys {
        if !data.confirmed_captures.contains(&key) {
            data.confirmed_captures.push(key);
        }
    }
    let surplus = data.confirmed_captures.len().saturating_sub(MAX_CONFIRMED);
    data.confirmed_captures.drain(..surplus);
}

/// The user wrote `doc`, or said yes to its captures. Those in `except` go on waiting.
pub fn confirm_captures(ws: &Workspace, path: &ItemPath, doc: &RequestDoc, except: &[Capture]) -> Result<()> {
    confirm_all(ws, &[(path.clone(), doc.clone(), except.to_vec())])?;
    if except.is_empty() && path.parent().is_some() { forget_revoked_captures(ws, path) } else { Ok(()) }
}

/// The same for several of one collection.
fn confirm_all(ws: &Workspace, requests: &[(ItemPath, RequestDoc, Vec<Capture>)]) -> Result<()> {
    let Some(collection) = requests.iter().find(|(path, ..)| path.parent().is_some()).map(|(path, ..)| path.collection()) else { return Ok(()) };
    let environments = environments_of(ws, collection)?;
    let mut wanted = Vec::new();
    for (path, doc, except) in requests {
        wanted.extend(keys(doc, &Inherited::of_request(ws, path)?, &with_each(&environments), except));
    }
    confirm_keys_of(ws, collection, wanted)?;
    note_confirmed_requests(ws, requests.iter().filter(|(.., except)| except.is_empty()).map(|(path, doc, _)| (path, doc)), &environments);
    Ok(())
}

/// For the reason, should they wait again. What cannot be read is not noted.
pub(crate) fn note_confirmed_requests<'a>(ws: &Workspace, requests: impl Iterator<Item = (&'a ItemPath, &'a RequestDoc)>, environments: &[Environment]) {
    let requests: Vec<_> = requests.filter(|(_, doc)| doc.captures.iter().any(|c| needs_a_yes(&c))).collect();
    if requests.is_empty() {
        return;
    }
    if let Ok(mask) = crate::chat_outbound_redaction::workspace_secrets(ws) {
        let noted = requests.into_iter().filter_map(|(path, doc)| Some((request_id(path), request_snapshot(ws, path, doc, environments, &mask).ok()??)));
        note_confirmed(ws, noted.collect());
    }
}

/// The yes to exactly these keys.
pub(crate) fn confirm_keys_of(ws: &Workspace, collection: &str, keys: Vec<String>) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    TrustedCollection::open(ws, collection)?.update(|data| confirm_keys(data, keys))?;
    bump_change_counter();
    Ok(())
}

/// The requests of an approved schedule or command line run: its question lists their captures and where they
/// go with this environment, so the yes covers that and no other.
pub(crate) fn planned_keys<'a>(requests: impl Iterator<Item = (&'a RequestDoc, &'a Inherited)>, environment: Option<&Environment>) -> Vec<String> {
    requests.flat_map(|(doc, inherited)| keys(doc, inherited, &[environment], &[])).collect()
}

/// Captures and value panels the user said yes to, below a folder the user is about to change something for
/// (the folder itself, or the environments of the collection). They stay confirmed; those that wait go on waiting.
pub struct KeptConfirmations {
    captures: Vec<(ItemPath, RequestDoc, Vec<Capture>)>,
    panels: KeptPanels,
}

impl KeptConfirmations {
    /// Before the write.
    pub fn of(ws: &Workspace, folder: &ItemPath) -> Result<Self> {
        let mut captures = Vec::new();
        let any = has_store(ws, folder.collection())? && !TrustedCollection::open(ws, folder.collection())?.confirmed_captures().is_empty();
        for path in if any { ws.request_paths_in(folder)? } else { Vec::new() } {
            // One that cannot be read has nothing to keep.
            let Ok(doc) = ws.read_request(&path) else { continue };
            if doc.captures.iter().any(|c| needs_a_yes(&c)) {
                let waiting = pending_captures(ws, &path, &doc)?;
                captures.push((path, doc, waiting));
            }
        }
        Ok(Self { captures, panels: KeptPanels::of(ws, folder) })
    }

    /// After the write.
    pub fn keep(self, ws: &Workspace) -> Result<()> {
        self.panels.keep(ws, None)?;
        confirm_all(ws, &self.captures)
    }
}

/// The user's save of folder settings: requests below send something else from now on.
pub fn save_folder_settings(ws: &Workspace, folder: &ItemPath, settings: &FolderSettings) -> Result<()> {
    let kept = KeptConfirmations::of(ws, folder)?;
    ws.write_folder_settings(folder, settings)?;
    kept.keep(ws)
}

/// The user gives an environment another name: panels and checks that use it follow, and what was confirmed stays so.
/// Approved schedules wait again, for their approval names the environment.
pub fn rename_environment_of_user(ws: &Workspace, collection: &str, from: &str, to: &str) -> Result<()> {
    let mut kept = KeptConfirmations::of(ws, &ItemPath::parse(collection)?)?;
    rename_environment(ws, collection, from, to)?;
    kept.panels.rename_environment(from, to.trim());
    kept.keep(ws).context("the environment is renamed, but confirmed captures and value panels wait for your confirmation again")
}

/// The user's own change of the environments of `collection`: `write` does it.
pub fn change_environments<T>(ws: &Workspace, collection: &str, write: impl FnOnce() -> Result<T>) -> Result<T> {
    let kept = KeptConfirmations::of(ws, &ItemPath::parse(collection)?)?;
    let written = write()?;
    kept.keep(ws).context("the environment is saved, but confirmed captures and value panels wait for your confirmation again")?;
    Ok(written)
}
