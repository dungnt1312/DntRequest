//! What the user said yes to and that goes somewhere else when an address changes: confirmed captures and value
//! panels, approved command line runs, scheduled checks and panels. By name, for the question about the change.

use crate::action_summary::{counted, name_list};
use crate::address_change::Side;
use crate::agent_approval_defaults::ApprovalPlace;
use crate::agent_approval_settings::ApprovalKind;
use crate::approvals_inbox_captures::has_store;
use crate::capture_approvals::keys_that_wait;
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::request_captures::CaptureScope;
use crate::request_destination::{places, with_each};
use crate::request_model::RequestDoc;
use crate::request_settings::ProxySetting;
use crate::schedule_approvals::approved_places;
use crate::trusted_collection_store::TrustedCollection;
use crate::value_panel_approvals::confirmed_panels;
use crate::variable_substitution::tokens;
use crate::workspace_store::Workspace;
use anyhow::Result;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct AddressUse {
    /// Requests with confirmed captures.
    pub captures: Vec<String>,
    pub runs: Vec<String>,
    /// Panels and checks.
    pub schedules: Vec<String>,
    pub value_panels: Vec<String>,
}

fn uses(sent: &RequestDoc, inherited: &Inherited, name: &str) -> bool {
    // A folder variable of that name stands in front of the one of the environment.
    if inherited.variables.iter().any(|v| v.value.key.trim() == name) {
        return false;
    }
    let proxy = match &sent.settings.proxy {
        ProxySetting::Url { url } => url.as_str(),
        _ => "",
    };
    [sent.url_with_path_values().concat().as_str(), proxy].iter().any(|text| tokens(text).iter().any(|(_, used)| *used == name))
}

/// What uses the variable `name` in an address, whatever part of it. `before`: what the yeses were given to.
pub(crate) fn address_use(ws: &Workspace, before: &Side, collection: &str, environment: &str, name: &str) -> Result<AddressUse> {
    let mut using = Vec::new();
    for path in ws.request_paths_in(&ItemPath::parse(collection)?)? {
        // One that cannot be read is not sent.
        let Ok(doc) = ws.read_request(&path) else { continue };
        let inherited = Inherited::of_request(ws, &path)?;
        if uses(&inherited.apply(&doc), &inherited, name) {
            using.push((path.clone(), path, doc));
        }
    }
    approvals_on(ws, before, collection, Some(environment), &using)
}

/// What the user said yes to on `requests`, each as (path now, path it had, content it had). `environment`: only what runs
/// with it.
pub(crate) fn approvals_on(ws: &Workspace, before: &Side, collection: &str, environment: Option<&str>, requests: &[(ItemPath, ItemPath, RequestDoc)]) -> Result<AddressUse> {
    let mut found = AddressUse::default();
    if requests.is_empty() || !has_store(ws, collection)? {
        return Ok(found);
    }
    let trusted = TrustedCollection::open(ws, collection)?;
    // What goes on without a yes does not wait again.
    let defaults = trusted.approval_defaults();
    for (path, was, doc) in requests.iter().filter(|(_, was, _)| !defaults.let_through(&ApprovalPlace::captures(Some(was)))) {
        let inherited = Inherited::load_from(was.parent().as_ref(), &before.settings)?;
        let sent = inherited.apply(doc);
        let places = places(&sent, &inherited, with_each(&before.environments));
        let waiting = keys_that_wait(doc, &sent, &places, trusted.confirmed_captures());
        let kept = |capture: &&crate::request_captures::Capture| {
            let missing = waiting.iter().find(|w| w.capture == **capture).map_or(0, |w| w.keys.len());
            capture.scope == CaptureScope::Environment && !capture.into.trim().is_empty() && missing < places.len()
        };
        if doc.captures.iter().any(|capture| kept(&capture)) {
            found.captures.push(path.to_string());
        }
    }
    let using: Vec<String> = requests.iter().map(|(_, was, _)| fold(was.as_str())).collect();
    for place in approved_places(ws, collection, &trusted.current()?) {
        let of_environment = environment.is_none_or(|wanted| place.environment.as_deref().is_some_and(|name| same_name(name, wanted)));
        let kind = if place.command_line { ApprovalKind::CommandLine } else { ApprovalKind::Schedules };
        if !defaults.is_allowed(kind) && of_environment && using.iter().any(|path| *path == place.path || path.starts_with(&format!("{}/", place.path))) {
            (if place.command_line { &mut found.runs } else { &mut found.schedules }).push(place.path);
        }
    }
    let concerned = |panel: &crate::dashboard_panel_store::Panel| using.contains(&fold(&panel.request)) && environment.is_none_or(|wanted| panel.environment.as_deref().is_none_or(|name| same_name(name, wanted)));
    found.value_panels = confirmed_panels(ws, collection, concerned)?.into_iter().map(|(name, _)| name).filter(|name| !defaults.let_through(&ApprovalPlace::panel(name))).collect();
    Ok(found)
}

impl AddressUse {
    fn count(&self) -> usize {
        self.runs.len() + self.schedules.len() + self.captures.len() + self.value_panels.len()
    }

    /// "2 approved runs (shop, shop/auth), 1 approved schedule (shop/list)"; `None` = nothing uses it.
    pub fn names(&self) -> Option<String> {
        let part = |names: &Vec<String>, what: &str, rest: &str| (!names.is_empty()).then(|| format!("{}{rest} ({})", counted(names.len(), what), name_list(names.iter().map(String::as_str))));
        let parts = [part(&self.runs, "approved run", ""), part(&self.schedules, "approved schedule", ""), part(&self.captures, "request", " with confirmed captures"), part(&self.value_panels, "value panel", "")];
        let said: Vec<String> = parts.into_iter().flatten().collect();
        (!said.is_empty()).then(|| said.join(", "))
    }

    pub fn text(&self) -> Option<String> {
        let one = self.count() == 1;
        self.names().map(|names| format!("{names} {} this variable in {} address", if one { "uses" } else { "use" }, if one { "its" } else { "their" }))
    }
}
