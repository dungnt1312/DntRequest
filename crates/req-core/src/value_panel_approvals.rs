//! Which "Value from response" panels may collect numbers. Such a panel sends nothing, but it takes a
//! number out of every answer to its request, the user's own ones included, and it is a workspace file, so
//! an agent or a copied folder can bring one. It collects only when the vault holds the user's yes to
//! exactly this request, environment, source and path under this panel's name, to what the request sends and to
//! where: the same rule as for captures (`capture_approvals::sent_part`, `request_destination`), so any change of that by somebody else makes
//! it wait again, while the user's own save keeps the yes (`KeptPanels`). Anything else waits, also a panel
//! from before this rule, since nobody can tell who wrote it. The functions here are for the UI; no tool
//! calls them. How a panel draws (title, unit, buckets) needs no new yes.

use crate::agent_approval_defaults::{ApprovalDefaults, ApprovalPlace, defaults_of, forget_revoked, rename_revoked_panel};
use crate::approvals_inbox_captures::has_store;
use crate::capture_approvals::sent_part;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::dashboard_panel_store::{Panel, PanelRef, list_panels, load_panel, save_panel};
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::request_address::AddressScope;
use crate::request_destination::{Destination, Place, environments_of, hosts_of_places, place_texts, places};
use crate::request_model::RequestDoc;
use crate::response_value_reading::metric_parts;
use crate::response_value_rule::ValueSource;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::waiting_reason::{Known, WaitReason, reason_of};
use crate::waiting_records::{Snapshot, note_confirmed, note_panel_gone, panel_id};
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Part of the vault: folded panel name -> `panel_key` for each environment the panel counts.
pub(crate) type ConfirmedPanels = BTreeMap<String, Vec<String>>;

/// The request of a panel as saved, with what it inherits, and where it goes with each environment the panel
/// counts.
struct SavedRequest {
    sent: RequestDoc,
    places: Vec<Place>,
}

impl SavedRequest {
    fn of(ws: &Workspace, path: &ItemPath, panel: &Panel, doc: &RequestDoc) -> Result<Self> {
        let inherited = Inherited::of_request(ws, path)?;
        let sent = inherited.apply(doc);
        let all = if path.parent().is_some() { environments_of(ws, path.collection())? } else { Vec::new() };
        let places = match &panel.environment {
            Some(name) => places(&sent, &inherited, [all.iter().find(|environment| same_name(&environment.name, name))]),
            None => places(&sent, &inherited, all.iter().map(Some).chain([None])),
        };
        Ok(Self { sent, places })
    }

    /// `None` when it cannot be read.
    fn read(ws: &Workspace, panel: &Panel) -> Option<Self> {
        let path = ItemPath::parse(&panel.request).ok()?;
        Self::of(ws, &path, panel, &ws.read_request(&path).ok()?).ok()
    }
}

/// What a yes was to before it covered where the request goes; `None` = not a value panel.
fn content_key(panel: &Panel, sent: Option<&RequestDoc>) -> Option<String> {
    let (request, environment, source, path) = metric_parts(&panel.request, panel.environment.as_deref(), panel.response_value.as_ref()?);
    let text = serde_json::to_string(&(request, environment, source, path, sent.map(sent_part))).unwrap_or_default();
    Some(Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// What the panel takes and its request sends, as a hash, and where that goes.
pub(crate) fn panel_content(ws: &Workspace, panel: &Panel) -> Option<(String, Vec<Place>)> {
    let saved = SavedRequest::read(ws, panel);
    let content = content_key(panel, saved.as_ref().map(|saved| &saved.sent))?;
    Some((content, saved.map(|saved| saved.places).unwrap_or_default()))
}

/// For the reason, should they wait again.
fn note_confirmed_panels<'a>(ws: &Workspace, panels: impl Iterator<Item = (PanelRef, &'a Panel)>) {
    let panels: Vec<_> = panels.filter(|(_, panel)| panel.response_value.is_some()).collect();
    if panels.is_empty() {
        return;
    }
    if let Ok(mask) = workspace_secrets(ws) {
        let noted = panels.into_iter().filter_map(|(id, panel)| panel_content(ws, panel).map(|(content, places)| (panel_id(&id), Snapshot::new(content, &places, &mask))));
        note_confirmed(ws, noted.collect());
    }
}

/// Why `shown` waits.
pub(crate) fn panel_reason(ws: &Workspace, shown: &WaitingValuePanel, known: Option<&Known>, mask: &SecretSet) -> Result<WaitReason> {
    let panel = load_panel(ws, &shown.id)?;
    let Some((content, places)) = panel_content(ws, &panel) else { return Ok(WaitReason::Unknown) };
    let vault = if has_store(ws, &shown.id.collection)? { TrustedCollection::open(ws, &shown.id.collection)?.current()? } else { Default::default() };
    let name = fold(&shown.id.name);
    let older = !vault.confirmed_value_panels.contains_key(&name) && vault.value_panels_of_older_version[&name].as_str() == Some(content.as_str());
    let hosts = hosts_of_places(&places);
    Ok(reason_of(known, &panel_id(&shown.id), &Snapshot::new(content, &places, mask), older, &hosts))
}

/// `None` = not a value panel. `sent` has what it inherits written out; without a request, a yes ends when one
/// appears.
fn panel_key(panel: &Panel, sent: Option<(&RequestDoc, &Destination)>) -> Option<String> {
    let rule = panel.response_value.as_ref()?;
    let (request, environment, source, path) = metric_parts(&panel.request, panel.environment.as_deref(), rule);
    // Plain texts: this cannot fail.
    let text = serde_json::to_string(&(request, environment, source, path, sent.map(|(sent, place)| (sent_part(sent), place)))).unwrap_or_default();
    Some(Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// One key per place; none = not a value panel.
fn panel_keys(panel: &Panel, saved: Option<&SavedRequest>) -> Vec<String> {
    match saved {
        Some(saved) => saved.places.iter().filter_map(|place| panel_key(panel, Some((&saved.sent, &place.key)))).collect(),
        None => panel_key(panel, None).into_iter().collect(),
    }
}

/// Without `collection.json` there is no store and no yes; opening one would make the file.
fn confirmed_in(ws: &Workspace, collection: &str) -> Result<ConfirmedPanels> {
    if !has_store(ws, collection)? {
        return Ok(ConfirmedPanels::new());
    }
    Ok(TrustedCollection::open(ws, collection)?.current()?.confirmed_value_panels)
}

fn is_confirmed(confirmed: &ConfirmedPanels, name: &str, keys: &[String]) -> bool {
    !keys.is_empty() && confirmed.get(&fold(name)).is_some_and(|known| keys.iter().all(|key| known.contains(key)))
}

/// The setting "Agent approvals" stands in for the yes to the panel `name`.
fn let_through(defaults: &ApprovalDefaults, name: &str) -> bool {
    defaults.let_through(&ApprovalPlace::panel(name))
}

/// Whether `panel`, a value panel, shows nothing until the user confirms it. Sends with an environment that
/// still has its yes are collected meanwhile (`only_confirmed`).
pub fn panel_waits(ws: &Workspace, id: &PanelRef, panel: &Panel) -> Result<bool> {
    Ok(has_no_yes(ws, id, panel)? && !let_through(&defaults_of(ws, &id.collection)?, &id.name))
}

fn has_no_yes(ws: &Workspace, id: &PanelRef, panel: &Panel) -> Result<bool> {
    Ok(panel.response_value.is_some() && !is_confirmed(&confirmed_in(ws, &id.collection)?, &id.name, &panel_keys(panel, SavedRequest::read(ws, panel).as_ref())))
}

/// Those of `panels` (all of the one request) that may collect. None when the store cannot be read. `sent` =
/// what was sent, with what it inherits, when that may differ from the file; `destination` = where a request goes with the variables of this send.
pub(crate) fn only_confirmed<T>(ws: &Workspace, request: &ItemPath, sent: Option<&RequestDoc>, destination: impl Fn(&RequestDoc) -> Destination, mut panels: Vec<(String, Panel, T)>) -> Vec<(String, Panel, T)> {
    if !panels.is_empty() {
        let confirmed = confirmed_in(ws, request.collection()).unwrap_or_default();
        let saved = || Some(Inherited::of_request(ws, request).ok()?.apply(&ws.read_request(request).ok()?));
        let sent = sent.cloned().or_else(saved);
        let sent = sent.map(|sent| (destination(&sent), sent));
        // By the setting only what the file says: a version the chat has staged is not applied yet.
        let is_saved = || sent.as_ref().is_some_and(|(_, sent)| saved().is_some_and(|saved| sent_part(&saved) == sent_part(sent)));
        let defaults = defaults_of(ws, request.collection()).unwrap_or_default();
        panels.retain(|(name, panel, _)| (let_through(&defaults, name) && is_saved()) || is_confirmed(&confirmed, name, panel_key(panel, sent.as_ref().map(|(destination, sent)| (sent, destination))).as_slice()));
    }
    panels
}

/// The value panels of `collection` that have the user's yes and count the answers of a request `concerned`
/// says yes to, as (name, panel).
pub(crate) fn confirmed_panels(ws: &Workspace, collection: &str, concerned: impl Fn(&Panel) -> bool) -> Result<Vec<(String, Panel)>> {
    let named = |name: &String| Some((name.clone(), load_panel(ws, &PanelRef::new(collection, name).ok()?).ok()?));
    Ok(confirmed_in(ws, collection)?.keys().filter_map(named).filter(|(_, panel)| panel.response_value.is_some() && concerned(panel)).collect())
}

fn change(ws: &Workspace, collection: &str, edit: impl FnOnce(&mut ConfirmedPanels)) -> Result<()> {
    TrustedCollection::open(ws, collection)?.update(|data| edit(&mut data.confirmed_value_panels))?;
    bump_change_counter();
    Ok(())
}

fn confirm(ws: &Workspace, id: &PanelRef, keys: Vec<String>) -> Result<()> {
    TrustedCollection::open(ws, &id.collection)?.update(|data| {
        data.confirmed_value_panels.insert(fold(&id.name), keys);
        forget_revoked(&mut data.revoked_defaults, &ApprovalPlace::panel(&id.name));
    })?;
    bump_change_counter();
    Ok(())
}

/// The user made or changed the panel: saving it is the yes to it.
pub fn save_panel_of_user(ws: &Workspace, id: &PanelRef, panel: &Panel) -> Result<()> {
    save_panel(ws, id, panel)?;
    let keys = panel_keys(panel, SavedRequest::read(ws, panel).as_ref());
    if keys.is_empty() {
        return forget_confirmation(ws, id);
    }
    confirm(ws, id, keys)?;
    note_confirmed_panels(ws, [(id.clone(), panel)].into_iter());
    Ok(())
}

/// The confirmed panels of a request, or of all requests in a folder, that the user is about to change. They
/// stay confirmed; those that wait go on waiting.
pub struct KeptPanels {
    collection: String,
    panels: Vec<(String, Panel, Option<RequestDoc>)>,
}

impl KeptPanels {
    /// Before the write. What cannot be read is not kept, so it waits.
    pub fn of(ws: &Workspace, path: &ItemPath) -> Self {
        let collection = path.collection().to_string();
        let confirmed = confirmed_in(ws, &collection).unwrap_or_default();
        let (at, inside) = (fold(path.as_str()), format!("{}/", fold(path.as_str())));
        let kept = |name: &String| {
            let panel = load_panel(ws, &PanelRef::new(&collection, name).ok()?).ok()?;
            let request = fold(&panel.request);
            let concerned = request == at || request.starts_with(&inside);
            let doc = ItemPath::parse(&panel.request).ok().and_then(|request| ws.read_request(&request).ok());
            (concerned && is_confirmed(&confirmed, name, &panel_keys(&panel, SavedRequest::read(ws, &panel).as_ref()))).then(|| (name.clone(), panel, doc))
        };
        let panels = confirmed.keys().filter_map(kept).collect();
        Self { collection, panels }
    }

    /// The write gives the environment `from` the name `to`, in the panels too.
    pub(crate) fn rename_environment(&mut self, from: &str, to: &str) {
        for (_, panel, _) in self.panels.iter_mut().filter(|(_, panel, _)| panel.environment.as_deref().is_some_and(|name| same_name(name, from))) {
            panel.environment = Some(to.to_string());
        }
    }

    /// After the write. `written`: the request, when it was one; the file may be somebody else's by now.
    pub fn keep(self, ws: &Workspace, written: Option<&RequestDoc>) -> Result<()> {
        let mut keys = Vec::new();
        for (name, panel, before) in &self.panels {
            let saved = written.or(before.as_ref()).map(|doc| SavedRequest::of(ws, &ItemPath::parse(&panel.request)?, panel, doc)).transpose()?;
            keys.push((name.clone(), panel_keys(panel, saved.as_ref())));
        }
        if keys.is_empty() {
            return Ok(());
        }
        change(ws, &self.collection, |confirmed| confirmed.extend(keys))?;
        // Of the file as it is now: when somebody else has changed it since, the panel waits and the note says less.
        note_confirmed_panels(ws, self.panels.iter().filter_map(|(name, panel, _)| Some((PanelRef::new(&self.collection, name).ok()?, panel))).filter(|(id, panel)| has_no_yes(ws, id, panel).is_ok_and(|waits| !waits)));
        Ok(())
    }
}

/// The user removed the panel: the same file put back later waits.
pub(crate) fn forget_confirmation(ws: &Workspace, id: &PanelRef) -> Result<()> {
    note_panel_gone(ws, id, None);
    change(ws, &id.collection, |confirmed| drop(confirmed.remove(&fold(&id.name))))
}

/// The user renamed the panel.
pub(crate) fn move_confirmation(ws: &Workspace, from: &PanelRef, to: &PanelRef) -> Result<()> {
    note_panel_gone(ws, from, Some(to));
    rename_revoked_panel(ws, from, to)?;
    change(ws, &from.collection, |confirmed| {
        if let Some(key) = confirmed.remove(&fold(&from.name)) {
            confirmed.insert(fold(&to.name), key);
        }
    })
}

/// A panel that waits, with all a yes is about. Texts are masked.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingValuePanel {
    pub id: PanelRef,
    pub request: String,
    pub method: String,
    /// Where the request goes, with the visible variables of the panel's environment (else the default one);
    /// empty when the request cannot be read.
    pub address: String,
    /// `None` = the answers of every environment.
    pub environment: Option<String>,
    pub source: ValueSource,
    pub path: String,
    /// Every address a yes covers, as "https://api.test with dev, prod".
    pub destinations: Vec<String>,
    /// What a yes stores.
    keys: Vec<String>,
}

impl WaitingValuePanel {
    /// Tells it from another content of the same panel.
    pub(crate) fn content(&self) -> String {
        self.keys.join(" ")
    }

    /// "GET https://api.test/stats"
    pub fn sends(&self) -> String {
        if self.method.is_empty() { "nothing yet: the request is not there".to_string() } else { format!("{} {}", self.method, self.address) }
    }
}

fn waiting(ws: &Workspace, id: &PanelRef, panel: &Panel, mask: &SecretSet) -> Result<Option<WaitingValuePanel>> {
    let Some(rule) = &panel.response_value else { return Ok(None) };
    // One reading for what is shown and what a yes stores.
    let path = ItemPath::parse(&panel.request)?;
    let doc = ws.read_request(&path).ok();
    let scope = AddressScope::of(ws, &path, panel.environment.as_deref())?;
    let saved = doc.as_ref().map(|doc| SavedRequest::of(ws, &path, panel, doc)).transpose()?;
    let keys = panel_keys(panel, saved.as_ref());
    if is_confirmed(&confirmed_in(ws, &id.collection)?, &id.name, &keys) {
        return Ok(None);
    }
    let shown = |text: &str| mask.mask(text.trim());
    let (method, address) = doc.map(|doc| (shown(&doc.method), shown(&scope.address(&doc)))).unwrap_or_default();
    let destinations = saved.map(|saved| place_texts(&saved.places)).unwrap_or_default().iter().map(|text| shown(text)).collect();
    Ok(Some(WaitingValuePanel { id: id.clone(), request: shown(&panel.request), method, address, environment: panel.environment.as_deref().map(shown), source: rule.source, path: shown(&rule.path), destinations, keys }))
}

pub(crate) fn waiting_value_panels(ws: &Workspace, mask: &SecretSet) -> Result<Vec<WaitingValuePanel>> {
    // A file that cannot be read collects nothing either.
    let readable = list_panels(ws)?.into_iter().filter_map(|(id, panel)| Some((id, panel.ok()?)));
    readable.filter_map(|(id, panel)| waiting(ws, &id, &panel, mask).transpose()).collect()
}

/// What to show for the panel `id`; `None` = it does not wait.
pub fn waiting_value_panel(ws: &Workspace, id: &PanelRef) -> Result<Option<WaitingValuePanel>> {
    let mask = crate::chat_outbound_redaction::workspace_secrets(ws).map_err(|error| error.context("the secrets of the workspace could not be read"))?;
    waiting(ws, id, &load_panel(ws, id)?, &mask)
}

/// The user read `shown` and said yes. Refused when the panel is another one by now.
pub fn confirm_shown_value_panel(ws: &Workspace, shown: &WaitingValuePanel) -> Result<()> {
    let now = waiting_value_panel(ws, &shown.id).with_context(|| format!("{} cannot be read any more", shown.id.key()))?;
    ensure!(now.as_ref() == Some(shown), "{} is not what was shown here any more, so nothing was confirmed. Look at it again.", shown.id.key());
    // The key of what was shown: a change made in this very moment is not covered by it.
    confirm(ws, &shown.id, shown.keys.clone())?;
    if let Ok(panel) = load_panel(ws, &shown.id)
        && has_no_yes(ws, &shown.id, &panel).is_ok_and(|waits| !waits)
    {
        note_confirmed_panels(ws, [(shown.id.clone(), &panel)].into_iter());
    }
    Ok(())
}
