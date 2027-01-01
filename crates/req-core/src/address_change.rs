//! Which requests would go to another server because of a change of something they only use: a folder setting,
//! a visible variable, their place in the tree, or their own address. Compared for every environment, before
//! and after, so that the question about the change can say it.

use crate::action_summary::{SummaryPlace, SummaryWriter, TLS, counted, name_list};
use crate::environment_store::Environment;
use crate::folder_settings::{FolderSettings, Inherited};
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::request_destination::{Place, all_places, environments_of};
use crate::request_model::RequestDoc;
use crate::workspace_store::Workspace;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

/// More pairs of old and new address than this are counted only.
const MAX_PAIRS: usize = 5;

/// The workspace on one side of the change.
pub(crate) struct Side<'a> {
    pub settings: Box<dyn Fn(&ItemPath) -> Result<FolderSettings> + 'a>,
    pub environments: Vec<Environment>,
}

/// One request on both sides.
pub(crate) struct Compared {
    pub before: (ItemPath, RequestDoc),
    pub after: (ItemPath, RequestDoc),
}

#[derive(Default)]
pub(crate) struct AddressChange {
    /// (old, new, environments) -> requests. `new` as the user may read it.
    pairs: BTreeMap<(String, String, Vec<String>), Vec<ItemPath>>,
    /// Requests that go elsewhere, by the path the user knows them by.
    pub moved: Vec<ItemPath>,
    /// Those of them sent without a check of the certificate.
    unverified: Vec<ItemPath>,
    /// New addresses nobody can fill in yet.
    not_known_yet: BTreeSet<String>,
    /// Every environment looked at.
    environments: usize,
}

impl<'a> Side<'a> {
    /// As the workspace is.
    pub fn now(ws: &'a Workspace, collection: &str) -> Result<Self> {
        Ok(Self { settings: Box::new(|folder| ws.read_folder_settings(folder)), environments: environments_of(ws, collection)? })
    }

    /// For one request, which outside of a collection has no environment.
    pub fn of_request(ws: &'a Workspace, path: &ItemPath) -> Result<Self> {
        if path.parent().is_some() && ws.root().join(path.collection()).is_dir() {
            return Self::now(ws, path.collection());
        }
        Ok(Self { settings: Box::new(|folder| ws.read_folder_settings(folder)), environments: Vec::new() })
    }

    /// The same with other settings of `folder`.
    pub fn with_folder(ws: &'a Workspace, folder: &'a ItemPath, settings: &'a FolderSettings) -> Result<Self> {
        let read = move |at: &ItemPath| if at == folder { Ok(settings.clone()) } else { ws.read_folder_settings(at) };
        Ok(Self { settings: Box::new(read), environments: environments_of(ws, folder.collection())? })
    }

    /// The same with `changed` in place of the environment of its name; `None` = it is not there.
    pub fn with_environment(ws: &'a Workspace, collection: &str, name: &str, changed: Option<Environment>) -> Result<Self> {
        let mut side = Self::now(ws, collection)?;
        side.environments.retain(|environment| !same_name(&environment.name, name));
        side.environments.extend(changed);
        Ok(side)
    }

    fn places(&self, (path, doc): &(ItemPath, RequestDoc)) -> Result<Vec<Place>> {
        let inherited = Inherited::load_from(path.parent().as_ref(), &self.settings)?;
        Ok(all_places(&inherited.apply(doc), &inherited, self.environments.iter().map(Some).chain([None])))
    }
}

/// Each new address of a request with one it had before; `None` = there is no address any more. Losing one
/// counts as a move: the next change could fill in another, and that one would replace nothing. A request that had no
/// address with any environment is not moved. `elsewhere`: it is in another collection, with other environments.
fn moves<'a>(before: &'a [Place], after: &'a [Place], elsewhere: bool) -> Vec<(&'a Place, Option<&'a Place>)> {
    fn of<'p>(places: &'p [Place], environment: &Option<String>) -> Option<&'p Place> {
        places.iter().find(|place| place.environment.as_deref().map(fold) == environment.as_deref().map(fold))
    }
    let known: Vec<&Place> = before.iter().filter(|place| place.key.known).collect();
    let has_address = after.iter().any(|place| place.key.known);
    let lost_or_changed = known.iter().filter_map(|old| match of(after, &old.environment) {
        Some(new) if new.key.known => (!new.key.same_place(&old.key)).then_some((*old, Some(new))),
        // A variable in place of a written address works with an environment only, which is no loss.
        Some(new) if old.environment.is_some() || !has_address => Some((*old, Some(new))),
        None if !has_address => Some((*old, None)),
        _ => None,
    });
    let gained = after.iter().filter(|new| new.key.known).filter_map(|new| {
        let compared: Vec<&Place> = match of(before, &new.environment) {
            Some(old) if old.key.known || old.environment.is_some() => return None,
            // Without an environment there was no address, but with one there was.
            Some(_) => known.clone(),
            None if elsewhere => known.clone(),
            // A new environment stands in place of none.
            None => known.iter().copied().filter(|old| old.environment.is_none()).collect(),
        };
        let moved = !compared.iter().any(|old| old.key.same_place(&new.key));
        compared.first().filter(|_| moved).map(|old| (*old, Some(new)))
    });
    lost_or_changed.chain(gained).collect()
}

/// `request` on both sides of a change of something else.
pub(crate) fn unchanged(path: ItemPath, doc: RequestDoc) -> Compared {
    Compared { before: (path.clone(), doc.clone()), after: (path, doc) }
}

impl AddressChange {
    pub fn between(before: &Side, after: &Side, requests: impl IntoIterator<Item = Compared>) -> Result<Self> {
        let mut out = Self { environments: before.environments.len(), ..Default::default() };
        for request in requests {
            let (was, will) = (before.places(&request.before)?, after.places(&request.after)?);
            let elsewhere = !same_name(request.before.0.collection(), request.after.0.collection());
            let mut found: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
            for (old, new) in moves(&was, &will, elsewhere) {
                let shown = new.map(|new| new.shown.clone()).unwrap_or_default();
                if new.is_none_or(|new| !new.key.known) {
                    out.not_known_yet.insert(shown.clone());
                }
                found.entry((old.shown.clone(), shown)).or_default().extend(new.map_or(&old.environment, |new| &new.environment).clone());
            }
            if found.is_empty() {
                continue;
            }
            let path = request.after.0;
            if !request.after.1.settings.verify_tls {
                out.unverified.push(path.clone());
            }
            for ((old, new), environments) in found {
                out.pairs.entry((old, new, environments)).or_default().push(path.clone());
            }
            out.moved.push(path);
        }
        Ok(out)
    }

    /// Leaves out the pairs that lead to `shown`, which the question names already.
    pub fn without(mut self, shown: &str) -> Self {
        self.pairs.retain(|(_, new, _), _| new != shown);
        self
    }

    /// `default`: the environment an address is read with when none is named.
    pub fn warn(&self, w: &mut SummaryWriter, default: Option<&str>) {
        let mut pairs: Vec<_> = self.pairs.iter().collect();
        // Those the user meets first: with the default environment, then the most requests.
        let with_default = |names: &[String]| names.is_empty() || names.len() == self.environments || default.is_some_and(|default| names.iter().any(|name| same_name(name, default)));
        pairs.sort_by_key(|((_, _, names), paths)| (!with_default(names), std::cmp::Reverse(paths.len())));
        for ((old, new, names), paths) in pairs.iter().take(MAX_PAIRS) {
            let with = if with_default(names) { String::new() } else { format!(" (environment {})", name_list(names.iter().map(String::as_str))) };
            let to = match new.as_str() {
                "" => format!("no address instead of {old}, so that the next change decides"),
                new if self.not_known_yet.contains(new) => format!("{new} (not known yet) instead of {old}"),
                new if new == old => format!("another address behind {new}"),
                new => format!("{new} instead of {old}"),
            };
            w.warn("Goes to", format!("{} would go to {to}{with}: {}", counted(paths.len(), "request"), name_list(paths.iter().map(ItemPath::as_str))));
        }
        if pairs.len() > MAX_PAIRS {
            w.warn("Goes to", format!("{} more changes of an address are not listed here", pairs.len() - MAX_PAIRS));
        }
        self.warn_unverified(w);
    }

    pub fn warn_unverified(&self, w: &mut SummaryWriter) {
        if !self.unverified.is_empty() {
            w.warn(TLS, format!("the certificate of the new address is not checked: verification is off in {}", name_list(self.unverified.iter().map(ItemPath::as_str))));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.moved.is_empty()
    }
}

/// Every request below `folder` that can be read, for a change of something else than the request. WebSockets
/// go to an address too, so their handshakes are among them.
pub(crate) fn requests_below(place: SummaryPlace, folder: &ItemPath) -> Result<Vec<(ItemPath, RequestDoc)>> {
    let paths = [place.ws.request_paths_in(folder)?, place.ws.websocket_paths_in(folder)?].concat();
    Ok(paths.into_iter().filter_map(|path| read_item(place, &path).ok().map(|doc| (path, doc))).collect())
}

fn read_item(place: SummaryPlace, path: &ItemPath) -> Result<RequestDoc> {
    if place.ws.is_websocket(path) { Ok(place.ws.read_websocket(path)?.handshake()?.0) } else { place.ws.read_request(path) }
}

/// What moves with `item`: the request, also when a folder beside it has its name, else all below the folder.
pub(crate) fn requests_of(place: SummaryPlace, item: &ItemPath) -> Result<Vec<(ItemPath, RequestDoc)>> {
    if place.ws.item_file(item)?.is_file() { Ok(vec![(item.clone(), read_item(place, item)?)]) } else { requests_below(place, item) }
}
