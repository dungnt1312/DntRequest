//! Captures that wait for the user, for the Approvals inbox: one entry per request with what the banner of
//! its Captures section shows. A yes counts for exactly what was shown: it is refused when the request, its
//! folder settings or its address are different by now.

use crate::agent_approval_defaults::{ApprovalDefaults, ApprovalPlace};
use crate::capture_approvals::{confirm_keys_of, forget_revoked_captures, has_older_yes, keys_that_wait, note_confirmed_requests};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::environment_store::Environment;
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::request_address::{AddressScope, default_environment_of};
use crate::request_captures::Capture;
use crate::request_destination::{environments_of, hosts_of_places, place_texts, places, with_each};
use crate::secret_mask::SecretSet;
use crate::send_record_request::template_url;
use crate::trusted_collection_store::TrustedCollection;
use crate::waiting_reason::{Known, WaitReason, reason_of};
use crate::waiting_records::{request_id, request_snapshot};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};

/// Texts are masked.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingCaptures {
    pub path: ItemPath,
    pub method: String,
    /// As written, with what the request inherits.
    pub url: String,
    /// The same with the visible variables of `environment` filled in.
    pub address: String,
    /// The default one of the collection.
    pub environment: Option<String>,
    /// Every address a yes covers, as "https://api.test with dev, prod".
    pub destinations: Vec<String>,
    pub captures: Vec<Capture>,
    /// What a yes stores (`capture_yes_key::capture_key`).
    keys: Vec<String>,
}

impl WaitingCaptures {
    /// Tells it from another content of the same request.
    pub(crate) fn content(&self) -> String {
        self.keys.join(" ")
    }
}

/// What the entries of one collection have in common.
pub(crate) struct CaptureSource {
    confirmed: Vec<String>,
    defaults: ApprovalDefaults,
    environment: Option<Environment>,
    environments: Vec<Environment>,
}

/// Without `collection.json` there is no store, and opening one would make the file.
pub(crate) fn has_store(ws: &Workspace, collection: &str) -> Result<bool> {
    Ok(ws.collection_dir(collection)?.join("collection.json").is_file())
}

impl CaptureSource {
    pub fn of(ws: &Workspace, collection: &str) -> Result<Self> {
        if !has_store(ws, collection)? {
            return Ok(Self { confirmed: Vec::new(), defaults: ApprovalDefaults::of_new_collection(ws), environment: None, environments: Vec::new() });
        }
        let trusted = TrustedCollection::open(ws, collection)?;
        let (confirmed, defaults) = (trusted.confirmed_captures().to_vec(), trusted.approval_defaults());
        // One that is gone fills nothing in; the names stay visible.
        Ok(Self { confirmed, defaults, environment: default_environment_of(ws, collection)?, environments: environments_of(ws, collection)? })
    }
}

impl CaptureSource {
    /// Captures of the request at `path` without a yes are applied all the same.
    pub fn lets_through(&self, path: &ItemPath) -> bool {
        self.defaults.let_through(&ApprovalPlace::captures(Some(path)))
    }
}

/// `None` when each capture of the request has its yes.
pub(crate) fn waiting_captures(ws: &Workspace, path: &ItemPath, source: &CaptureSource, mask: &SecretSet) -> Result<Option<WaitingCaptures>> {
    let doc = ws.read_request(path)?;
    if doc.captures.is_empty() {
        return Ok(None);
    }
    let inherited = Inherited::of_request(ws, path)?;
    let sent = inherited.apply(&doc);
    let places = places(&sent, &inherited, with_each(&source.environments));
    let waiting = keys_that_wait(&doc, &sent, &places, &source.confirmed);
    if waiting.is_empty() {
        return Ok(None);
    }
    let destinations = place_texts(places.iter().enumerate().filter(|(at, _)| waiting.iter().any(|w| w.places.contains(at))).map(|(_, place)| place));
    let scope = AddressScope::new(inherited, source.environment.as_ref());
    let shown = |capture: Capture| Capture { path: mask.mask(&capture.path), regex: mask.mask(&capture.regex), into: mask.mask(capture.into.trim()), ..capture };
    Ok(Some(WaitingCaptures {
        path: path.clone(),
        method: mask.mask(&sent.method),
        url: template_url(&sent, mask),
        address: mask.mask(&scope.address(&doc)),
        environment: source.environment.as_ref().map(|environment| environment.name.clone()),
        destinations: destinations.iter().map(|text| mask.mask(text)).collect(),
        keys: waiting.iter().flat_map(|w| w.keys.clone()).collect(),
        captures: waiting.into_iter().map(|w| shown(w.capture)).collect(),
    }))
}

impl CaptureSource {
    /// Why the captures of the request at `path` wait.
    pub fn reason(&self, ws: &Workspace, path: &ItemPath, known: Option<&Known>, mask: &SecretSet) -> Result<WaitReason> {
        let doc = ws.read_request(path)?;
        let inherited = Inherited::of_request(ws, path)?;
        let sent = inherited.apply(&doc);
        let places = places(&sent, &inherited, with_each(&self.environments));
        let waiting = keys_that_wait(&doc, &sent, &places, &self.confirmed);
        let older = has_older_yes(&sent, &waiting, places.len(), &self.confirmed);
        let Some(now) = request_snapshot(ws, path, &doc, &self.environments, mask)? else { return Ok(WaitReason::Unknown) };
        Ok(reason_of(known, &request_id(path), &now, older, &hosts_of_places(&places)))
    }
}

/// Whether there is a yes to exactly `shown`. An equal request shares it.
pub(crate) fn is_confirmed(ws: &Workspace, shown: &WaitingCaptures) -> bool {
    TrustedCollection::open(ws, shown.path.collection()).is_ok_and(|trusted| shown.keys.iter().all(|key| trusted.confirmed_captures().contains(key)))
}

/// The user read `shown` and said yes. For the UI; no tool calls it.
pub fn confirm_shown_captures(ws: &Workspace, shown: &WaitingCaptures) -> Result<()> {
    let collection = shown.path.collection();
    let mask = workspace_secrets(ws).map_err(|error| error.context("the secrets of the workspace could not be read"))?;
    let now = waiting_captures(ws, &shown.path, &CaptureSource::of(ws, collection)?, &mask).with_context(|| format!("{} cannot be read any more", shown.path))?;
    ensure!(now.as_ref() == Some(shown), "{} is not what was shown here any more, so nothing was confirmed. Look at it again.", shown.path);
    // The keys of what was shown: a change made in this very moment is not covered by them.
    confirm_keys_of(ws, collection, shown.keys.clone())?;
    forget_revoked_captures(ws, &shown.path)?;
    if let (Ok(doc), Ok(environments)) = (ws.read_request(&shown.path), environments_of(ws, collection)) {
        note_confirmed_requests(ws, [(&shown.path, &doc)].into_iter(), &environments);
    }
    Ok(())
}
