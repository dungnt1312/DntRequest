//! An update of a collection from a newer OpenAPI file in the words of its question. Where existing requests go is
//! compared for all parts together: one part alone may move nothing.

use crate::action_summary::{SummaryPlace, SummaryWriter, counted, name_list};
use crate::action_summary_addresses::describe_addresses;
use crate::action_summary_batch::describe_batch;
use crate::action_summary_environments::describe_new_environment;
use crate::action_summary_rows::{auth_text, rows};
use crate::address_change::{AddressChange, Compared, Side, requests_below};
use crate::chat_change::Change;
use crate::folder_settings::FolderSettings;
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::openapi_update_plan::OpenApiUpdate;
use crate::request_model::RequestDoc;
use crate::text_diff::DiffKind;
use crate::workspace_store::{REQUEST_SUFFIX, Workspace};
use anyhow::Result;
use std::collections::BTreeMap;

/// The existing requests on both sides, all parts of the update done.
fn addresses<'a>(place: SummaryPlace<'a>, real: &'a Workspace, update: &'a OpenApiUpdate) -> Result<(Side<'a>, AddressChange, Vec<Compared>)> {
    let root = update.root()?;
    let environments = Side::now(real, &update.collection)?.environments;
    let mut changed = environments.clone();
    changed.retain(|environment| !update.environments.iter().any(|new| same_name(&new.name, &environment.name)));
    changed.extend(update.environments.iter().cloned());
    let before = Side { settings: Box::new(|folder: &ItemPath| place.ws.read_folder_settings(folder)), environments };
    let top = root.clone();
    let settings = move |folder: &ItemPath| match &update.settings {
        Some(new) if *folder == top => Ok(new.clone()),
        _ => place.ws.read_folder_settings(folder),
    };
    let after = Side { settings: Box::new(settings), environments: changed };
    let written: BTreeMap<String, RequestDoc> = update.changes.iter().filter_map(|change| match change {
        Change::File { rel, after: Some(text), .. } => Some((fold(rel.strip_suffix(REQUEST_SUFFIX)?), serde_json::from_str(text).ok()?)),
        _ => None,
    }).collect();
    let requests = requests_below(place, &root)?;
    let pairs = || requests.iter().map(|(path, doc)| Compared { before: (path.clone(), doc.clone()), after: (path.clone(), written.get(&fold(path.as_str())).unwrap_or(doc).clone()) });
    let change = AddressChange::between(&before, &after, pairs())?;
    Ok((before, change, pairs().collect()))
}

fn describe_settings(w: &mut SummaryWriter, old: &FolderSettings, new: &FolderSettings) {
    if old.base_url != new.base_url {
        w.change("Base URL", &old.base_url, &new.base_url);
    }
    if old.auth != new.auth {
        w.change("Auth", &auth_text(&old.auth), &auth_text(&new.auth));
    }
    rows(w, "Headers", &old.headers, &new.headers);
    rows(w, "Variables", &old.variables, &new.variables);
}

fn describe_environment(w: &mut SummaryWriter, change: &Change) {
    match change {
        Change::NewEnvironment { collection, environment } => {
            let mut one = w.another();
            describe_new_environment(&mut one, collection, environment);
            w.say("New environment", &environment.name);
            w.take_in(&format!("Environment {}", environment.name), one);
        }
        Change::Variables { environment, edits, .. } => {
            w.say("Environment", format!("{environment}: {}", name_list(edits.iter().map(|edit| edit.key.as_str()))));
            let texts: Vec<String> = edits.iter().map(|edit| edit.value.as_ref().map_or_else(|| format!("{}: a new secret without a value", edit.key), |value| format!("{} = {value}", edit.key))).collect();
            w.detail(&format!("Environment {environment}"), texts.iter().map(|text| (DiffKind::Added, text.as_str())));
        }
        _ => {}
    }
}

/// `place`: with the workspace the requests are in, which in review mode is the review copy.
pub(crate) fn describe_update(w: &mut SummaryWriter, place: SummaryPlace, real: &Workspace, update: &OpenApiUpdate) {
    w.say("Updates", format!("collection {} from the OpenAPI file of {}: {} new, {} changed, {} as they are", update.collection, update.api_title, counted(update.added.len(), "request"), update.changed.len(), update.unchanged));
    if let Some(old) = &update.other_api {
        w.warn("Another API", format!("the collection was imported from {}, this file is {}", if old.is_empty() { "an API without a name" } else { old }, update.api_title));
    }
    match addresses(place, real, update) {
        Ok((before, change, requests)) => drop(describe_addresses(w, SummaryPlace { ws: real, ..place }, &before, Ok((change, requests)), &update.collection, None)),
        Err(_) => {
            w.warn("Goes to", "not known: the environments or settings of the collection cannot be read");
            w.always_ask();
        }
    }
    update.changes.iter().for_each(|change| describe_environment(w, change));
    if let (Some(new), Ok(old)) = (&update.settings, update.root().and_then(|root| place.ws.read_folder_settings(&root))) {
        describe_settings(w, &old, new);
    }
    if !update.removed.is_empty() {
        w.say("Not in the API", format!("{}, which stay: {}", counted(update.removed.len(), "request"), name_list(update.removed.iter().map(String::as_str))));
        w.detail("No longer in the API, not deleted", update.removed.iter().map(|path| (DiffKind::Same, path.as_str())));
    }
    if !update.notes.is_empty() {
        w.say("Notes", format!("{}, see the details", counted(update.notes.len(), "remark")));
        w.detail("Notes", update.notes.iter().map(|note| (DiffKind::Same, note.as_str())));
    }
    let requests: Vec<Change> = update.changes.iter().filter(|change| change.rel().is_some_and(|rel| rel.ends_with(REQUEST_SUFFIX))).cloned().collect();
    if !requests.is_empty() {
        describe_batch(w, place, &requests);
    }
}
