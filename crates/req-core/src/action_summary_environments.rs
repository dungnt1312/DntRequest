//! Whole environments in the words of a question: a new one, another name, another default, one that is deleted. Names
//! of variables and cookies only; values are shown of visible variables, and pass the mask like everything else.

use crate::action_summary::{SummaryPlace, SummaryWriter, TLS, counted, name_list};
use crate::address_change::Side;
use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_change::{EnvironmentChange, default_of};
use crate::environment_store::Environment;
use crate::environment_use::EnvironmentUse;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::request_address::{AddressScope, named_origin};
use crate::request_model::RequestDoc;
use crate::text_diff::DiffKind;
use crate::variable_address_use::approvals_on;
use crate::workspace_store::Workspace;
use anyhow::Result;
use std::collections::BTreeMap;

/// More pairs of old and new address than this are counted only.
const MAX_PAIRS: usize = 5;

pub(crate) fn describe_new_environment(w: &mut SummaryWriter, collection: &str, environment: &Environment) {
    w.say("New environment", format!("{} of {collection}", environment.name));
    if environment.production {
        w.say("Production", "yes: agents and schedules start with what a production environment lets them do");
    }
    let of = |secret: bool| environment.variables.iter().filter(move |v| v.secret == secret);
    let names = |secret: bool| name_list(of(secret).map(|v| v.key.trim()));
    if of(false).next().is_some() {
        w.say("Variables", format!("{}: {}", of(false).count(), names(false)));
        w.detail("Variables", of(false).map(|v| format!("{}: {}", v.key.trim(), v.value)).collect::<Vec<_>>().iter().map(|line| (DiffKind::Added, line.as_str())));
    }
    if of(true).next().is_some() {
        let empty = of(true).all(|v| v.value.is_empty());
        w.say("Secrets", format!("{}: {}{}", of(true).count(), names(true), if empty { ", without a value" } else { ", values not shown" }));
    }
}

/// Every request of the collection, as `approvals_on` takes it.
fn all_requests(ws: &Workspace, collection: &str) -> Result<Vec<(ItemPath, ItemPath, RequestDoc)>> {
    let read = |path: ItemPath| Some((path.clone(), path.clone(), ws.read_request(&path).ok()?));
    Ok(ws.request_paths_in(&ItemPath::parse(collection)?)?.into_iter().filter_map(read).collect())
}

/// Which yeses of the user end with the name.
fn warn_of_approvals(w: &mut SummaryWriter, place: SummaryPlace, collection: &str, name: &str) {
    let ending = || approvals_on(place.ws, &Side::now(place.ws, collection)?, collection, Some(name), &all_requests(place.ws, collection)?);
    match ending() {
        Ok(ending) => ending.names().into_iter().for_each(|names| w.warn("Approvals", format!("{names} will wait for you again"))),
        Err(_) => w.warn("Approvals", "not known: the approvals of the collection cannot be read"),
    }
}

fn is_production(place: SummaryPlace, collection: &str, name: &str) -> bool {
    CollectionEnvironments::open(place.ws, collection).is_ok_and(|store| store.trusted.environment_policy(name).0)
}

fn describe_rename(w: &mut SummaryWriter, place: SummaryPlace, collection: &str, from: &str, to: &str) {
    w.moves_requests();
    w.change("Renames", from, to);
    w.say("Collection", collection);
    let known = |name: &str| CollectionEnvironments::open(place.ws, collection).is_ok_and(|store| store.find(name).is_ok_and(|found| found.is_some()));
    // Afterwards it has the new name.
    let now = if known(from) { from } else { to };
    if is_production(place, collection, now) {
        w.always_ask();
        w.warn("Production", format!("{from} is a production environment"));
    }
    if let Ok(Some(used)) = EnvironmentUse::of(place.ws, collection, now).map(|used| used.text()) {
        w.say("Changes too", used);
    }
    warn_of_approvals(w, place, collection, now);
}

/// Where requests that name no environment go, before and after, and those of them sent without a check of the certificate.
type DefaultAddresses = (BTreeMap<(String, String), usize>, Vec<ItemPath>);

fn default_addresses(ws: &Workspace, collection: &str, before: Option<&str>, after: &str) -> Result<DefaultAddresses> {
    let (mut pairs, mut unverified) = (BTreeMap::new(), Vec::new());
    for (path, _, doc) in all_requests(ws, collection)? {
        let address = |environment: Option<&str>| anyhow::Ok(named_origin(&AddressScope::with(ws, &path, environment)?.address(&doc)));
        let (old, new) = (address(before)?, address(Some(after))?);
        if old != new {
            *pairs.entry((old, new)).or_default() += 1;
            if !doc.settings.verify_tls {
                unverified.push(path);
            }
        }
    }
    Ok((pairs, unverified))
}

fn describe_default(w: &mut SummaryWriter, place: SummaryPlace, collection: &str, before: Option<&str>, after: &str) {
    w.moves_requests();
    w.warn("Default environment", format!("{after} instead of {} in {collection}: requests that name none use it, in panels that show the collection for the first time and in calls of agents", before.unwrap_or("none")));
    if is_production(place, collection, after) {
        w.warn("Production", format!("{after} is a production environment"));
    }
    match default_addresses(place.ws, collection, before, after) {
        Ok((pairs, unverified)) => {
            for ((old, new), requests) in pairs.iter().take(MAX_PAIRS) {
                w.warn("Goes to", format!("{} instead of {} without a named environment: {}", if new.is_empty() { "an address not known yet" } else { new }, if old.is_empty() { "nowhere" } else { old }, counted(*requests, "request")));
            }
            if pairs.len() > MAX_PAIRS {
                w.warn("Goes to", format!("{} more", counted(pairs.len() - MAX_PAIRS, "other address")));
            }
            if !unverified.is_empty() {
                w.always_ask();
                w.warn(TLS, format!("the certificate of the new address is not checked: verification is off in {}", name_list(unverified.iter().map(ItemPath::as_str))));
            }
        }
        Err(_) => {
            w.always_ask();
            w.warn("Goes to", "not known: the environments of the collection cannot be read");
        }
    }
}

/// `new_default`: the one that takes its place, in the same call.
fn describe_delete(w: &mut SummaryWriter, place: SummaryPlace, collection: &str, name: &str) {
    w.always_ask();
    let store = CollectionEnvironments::open(place.ws, collection);
    let Some(environment) = store.as_ref().ok().and_then(|store| store.load(name).ok()) else {
        // It has happened already.
        return w.warn("Deletes", format!("environment {name} of {collection}"));
    };
    w.warn("Deletes", format!("environment {name} of {collection} with {}. There is no trash: only \"Undo\" brings the variables back, until the app is closed", counted(environment.variables.len(), "variable")));
    let secrets: Vec<&str> = environment.variables.iter().filter(|v| v.secret).map(|v| v.key.trim()).collect();
    if !secrets.is_empty() {
        w.warn("Secrets lost", format!("{}: {}", secrets.len(), name_list(secrets.iter().copied())));
        w.detail("Secrets lost", secrets.iter().map(|name| (DiffKind::Removed, *name)));
    }
    if let Ok(store) = &store {
        match store.trusted.cookie_jar().list(Some(name)) {
            Ok(cookies) if cookies.is_empty() => {}
            Ok(cookies) => w.warn("Cookies", format!("{} deleted, which \"Undo\" does not bring back: {}", counted(cookies.len(), "cookie"), name_list(cookies.iter().map(|cookie| cookie.name.as_str())))),
            Err(_) => w.warn("Cookies", "deleted; how many cannot be read"),
        }
        if !store.trusted.oauth_of(name).is_default() {
            w.warn("Sign-in", "the OAuth 2 settings and tokens of the environment are deleted");
        }
    }
    if let Ok(Some(used)) = EnvironmentUse::of(place.ws, collection, name).map(|used| used.text()) {
        w.warn("Used by", format!("{used}, which cannot run without it"));
    }
    if default_of(place.ws, collection).is_ok_and(|default| default.is_some_and(|default| same_name(&default, name))) {
        w.say("Default environment", format!("{name} is the one of {collection} now"));
    }
    warn_of_approvals(w, place, collection, name);
}

pub(crate) fn describe_environment_change(w: &mut SummaryWriter, place: SummaryPlace, change: &EnvironmentChange) {
    match change {
        EnvironmentChange::Rename { collection, from, to } => describe_rename(w, place, collection, from, to),
        EnvironmentChange::Default { collection, before, after } => describe_default(w, place, collection, before.as_deref(), after),
        EnvironmentChange::Delete { collection, name, .. } => describe_delete(w, place, collection, name),
    }
}

/// What the change is based on: a yes to it is none to another state. Only its hash is kept.
pub(crate) fn environment_state(ws: &Workspace, collection: &str, names: &[&str]) -> String {
    let state = || {
        let store = CollectionEnvironments::open(ws, collection)?;
        let one = |name: &&str| {
            let environment = store.find(name)?.map(|found| store.load(&found)).transpose()?;
            let used = EnvironmentUse::of(ws, collection, name)?;
            let cookies = store.trusted.cookie_jar().list(Some(name))?.iter().map(|cookie| format!("{} {} {}", cookie.domain, cookie.path, cookie.name)).collect::<Vec<_>>();
            anyhow::Ok(format!("{} {:?} {cookies:?}", serde_json::to_string(&environment)?, used.text()))
        };
        anyhow::Ok(format!("{:?} {:?}", default_of(ws, collection)?, names.iter().map(one).collect::<Result<Vec<_>>>()?))
    };
    state().unwrap_or_else(|error| format!("{error:#}"))
}
