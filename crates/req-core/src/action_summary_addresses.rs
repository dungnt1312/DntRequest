//! The part of a question that says which requests go to another server after the change, and which yeses of
//! the user end with that: for folder settings, moves, environment variables and the request itself.

use crate::action_summary::{SummaryPlace, SummaryWriter};
use crate::address_change::{AddressChange, Compared, Side, requests_below, requests_of, unchanged};
use crate::environment_store::Environment;
use crate::folder_settings::FolderSettings;
use crate::item_path::ItemPath;
use crate::request_address::default_environment_of;
use crate::request_destination::environments_of;
use crate::request_model::RequestDoc;
use crate::variable_address_use::approvals_on;
use crate::variable_edit::{VariableEdit, edited};
use anyhow::Result;

/// The warning that requests go somewhere else, and which yeses of the user end with it. Marks the change as one
/// the user is asked about unless their setting lets it through, and always when it cannot be worked out.
pub(crate) fn describe_addresses(w: &mut SummaryWriter, place: SummaryPlace, before: &Side, change: Result<(AddressChange, Vec<Compared>)>, collection: &str, environment: Option<&str>) -> bool {
    let default = default_environment_of(place.ws, collection).ok().flatten();
    let worked_out = change.and_then(|(change, requests)| {
        if requests.iter().any(|request| change.moved.contains(&request.after.0) && !request.after.1.settings.verify_tls) {
            w.always_ask();
        }
        change.warn(w, default.as_ref().map(|environment| environment.name.as_str()));
        // Said by "Used by" for a variable.
        if environment.is_none() {
            let moved: Vec<_> = requests.into_iter().filter(|request| change.moved.contains(&request.after.0)).map(|request| (request.after.0, request.before.0, request.before.1)).collect();
            if let Some(names) = approvals_on(place.ws, before, collection, None, &moved)?.names() {
                w.warn("Approvals", format!("{names} will wait for you again"));
            }
        }
        Ok(!change.is_empty())
    });
    let moved = worked_out.unwrap_or_else(|_| {
        w.warn("Goes to", "not known: the addresses or approvals of the collection cannot be read");
        w.always_ask();
        true
    });
    if moved {
        w.moves_requests();
    }
    moved
}

fn compared(before: &Side, after: &Side, requests: Vec<(ItemPath, RequestDoc)>) -> Result<(AddressChange, Vec<Compared>)> {
    let pairs = || requests.iter().map(|(path, doc)| unchanged(path.clone(), doc.clone()));
    Ok((AddressChange::between(before, after, pairs())?, pairs().collect()))
}

pub(crate) fn describe_moved_requests(w: &mut SummaryWriter, place: SummaryPlace, folder: &ItemPath, old: &FolderSettings, new: &FolderSettings) -> bool {
    let sides = Side::with_folder(place.ws, folder, old).and_then(|before| Ok((before, Side::with_folder(place.ws, folder, new)?)));
    match sides {
        Ok((before, after)) => {
            let change = requests_below(place, folder).and_then(|requests| compared(&before, &after, requests));
            describe_addresses(w, place, &before, change, folder.collection(), None)
        }
        Err(_) => {
            w.warn("Goes to", "not known: the environments of the collection cannot be read");
            w.always_ask();
            true
        }
    }
}

/// A request or folder in another folder inherits another base URL and other variables.
pub(crate) fn describe_moved_item(w: &mut SummaryWriter, place: SummaryPlace, from: &ItemPath, to: &ItemPath) {
    let other = |path: &ItemPath, here: &ItemPath, there: &ItemPath| {
        let rest = path.as_str().strip_prefix(here.as_str()).filter(|rest| rest.is_empty() || rest.starts_with('/'))?;
        ItemPath::parse(&format!("{there}{rest}")).ok()
    };
    // The files are at one of the two places, before the move or after it.
    let read = |path: &ItemPath, here: &ItemPath, there: &ItemPath| match other(path, here, there).filter(|_| !place.ws.root().join(path.as_str()).is_dir()) {
        Some(at) => place.ws.read_folder_settings(&at),
        None => place.ws.read_folder_settings(path),
    };
    let planned = place.ws.exists(from);
    let now = if planned { from } else { to };
    let is_request = place.ws.item_file(now).is_ok_and(|file| file.is_file());
    // A request outside of a collection has no environment, and a collection that comes to be with the move has none yet.
    let environments = |here: &ItemPath| {
        let none = (is_request && here.parent().is_none()) || (planned && !place.ws.root().join(here.collection()).is_dir());
        if none { Ok(Vec::new()) } else { environments_of(place.ws, here.collection()) }
    };
    let side = |here: &ItemPath, there: &ItemPath| anyhow::Ok(Side { settings: { let (here, there) = (here.clone(), there.clone()); Box::new(move |path: &ItemPath| read(path, &here, &there)) }, environments: environments(here)? });
    let work = || {
        let (before, after) = (side(from, to)?, side(to, from)?);
        let requests = requests_of(place, now)?;
        let pair = |(path, doc): &(ItemPath, RequestDoc)| Some(Compared { before: (other(path, now, from)?, doc.clone()), after: (other(path, now, to)?, doc.clone()) });
        let change = AddressChange::between(&before, &after, requests.iter().filter_map(pair))?;
        anyhow::Ok((before, change, requests.iter().filter_map(pair).collect::<Vec<_>>()))
    };
    match work() {
        Ok((before, change, requests)) => drop(describe_addresses(w, place, &before, Ok((change, requests)), from.collection(), None)),
        Err(_) => {
            w.warn("Goes to", "not known: the settings of one of the folders cannot be read");
            w.always_ask();
        }
    }
}

/// The addresses that change with these variables, all of them together. Returns the state before, for `address_use`.
pub(crate) fn describe_variable_addresses<'a>(w: &mut SummaryWriter, place: SummaryPlace<'a>, collection: &str, name: &str, before: Option<&Environment>, edits: &[VariableEdit]) -> Option<Side<'a>> {
    let changed = edited(before, name, edits);
    let sides = Side::with_environment(place.ws, collection, name, before.cloned()).and_then(|old| Ok((old, Side::with_environment(place.ws, collection, name, Some(changed))?)));
    let Ok((was, will)) = sides else { 
        w.warn("Used by", "not known: the environments of the collection cannot be read");
        w.always_ask();
        return None;
    };
    let change = ItemPath::parse(collection).and_then(|folder| compared(&was, &will, requests_below(place, &folder)?));
    describe_addresses(w, place, &was, change, collection, Some(name));
    Some(was)
}

/// `shown`: the new address the question has warned about already.
pub(crate) fn describe_saved_request(w: &mut SummaryWriter, place: SummaryPlace, path: &ItemPath, old: &RequestDoc, new: &RequestDoc, shown: Option<&str>) {
    let work = || {
        let (before, after) = (Side::of_request(place.ws, path)?, Side::of_request(place.ws, path)?);
        let request = || Compared { before: (path.clone(), old.clone()), after: (path.clone(), new.clone()) };
        let change = AddressChange::between(&before, &after, [request()])?;
        let change = if let Some(shown) = shown { change.without(shown) } else { change };
        anyhow::Ok((before, (change, vec![request()])))
    };
    match work() {
        Ok((before, change)) => drop(describe_addresses(w, place, &before, Ok(change), path.collection(), None)),
        Err(_) => {
            w.warn("Goes to", "not known for every environment: they cannot be read");
            w.always_ask();
        }
    }
}
