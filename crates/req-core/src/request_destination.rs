//! Where a request really goes with each environment it can be sent with: scheme, host and port as on the
//! wire, and the path there. A yes to a capture or a value panel is a yes to that (`capture_yes_key`, `value_panel_approvals`).
//! There is one key per environment, so a yes ends for exactly the environment whose address moved, and a send
//! needs to know its own environment only. The values of secrets take part (hashed), as in
//! `schedule_fingerprint`: a secret can be the address.

use crate::approvals_inbox_captures::has_store;
use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_store::Environment;
use crate::folder_settings::{FromFolder, Inherited};
use crate::http_request_resolve::wire_origin;
use crate::name_match::fold;
use crate::request_address::{AddressScope, named_origin, origin};
use crate::request_model::{AuthConfig, KeyValue, RequestDoc};
use crate::request_settings::ProxySetting;
use crate::send_record_request::{enabled, vars_with_names};
use crate::url_path_variables::filled_url;
use crate::variable_substitution::{VarMap, substitute, tokens};
use crate::workspace_store::Workspace;
use anyhow::Result;
use reqwest::Url;
use serde::Serialize;
use std::collections::BTreeMap;

/// One destination of a request, as it goes into a key. No `Debug`: a secret may be part of it.
#[derive(Clone, PartialEq, Serialize)]
pub(crate) struct Destination {
    /// Folded name; `None` = sent without one, or no address is known yet.
    environment: Option<String>,
    origin: String,
    proxy: String,
    /// Folder variables the request uses. They hide those of the environment.
    variables: Vec<(String, String)>,
    #[serde(skip)]
    pub known: bool,
    /// Without the query, with the visible variables filled in. Secrets stay `{{name}}`: one that a run captured has
    /// another value every time.
    #[serde(skip)]
    pub path: String,
    /// Values of the `Host` headers the request brings of its own: behind one address they choose the server that answers.
    /// Secrets as in `path`.
    #[serde(skip)]
    pub hosts: Vec<String>,
}

/// Every environment of the collection; none without `collection.json`, since opening the store would make it.
pub(crate) fn environments_of(ws: &Workspace, collection: &str) -> Result<Vec<Environment>> {
    if !has_store(ws, collection)? {
        return Ok(Vec::new());
    }
    let store = CollectionEnvironments::open(ws, collection)?;
    store.list()?.iter().map(|name| store.load(name)).collect()
}

fn used_variables(sent: &RequestDoc, inherited: &Inherited) -> Vec<(String, String)> {
    if inherited.variables.is_empty() {
        return Vec::new();
    }
    // The names are plain, so escaping changes none of them.
    let text = serde_json::to_string(sent).unwrap_or_default();
    let used: Vec<&str> = tokens(&text).into_iter().map(|(_, name)| name).collect();
    let row = |FromFolder { value: KeyValue { key, value, .. }, .. }: &FromFolder<KeyValue>| (key.trim().to_string(), value.clone());
    let mut rows: Vec<_> = inherited.variables.iter().map(row).filter(|(name, _)| used.contains(&name.as_str())).collect();
    rows.sort();
    rows
}

/// Those of `texts` that are made up anew for each send get a fixed value.
fn fix_dynamic(vars: &mut VarMap, texts: &[&str]) {
    vars.retain(|name, _| !name.starts_with('$'));
    let names = texts.iter().flat_map(|text| tokens(text)).filter(|(_, name)| name.starts_with('$'));
    vars.extend(names.map(|(_, name)| (name.to_string(), "0".to_string())).collect::<Vec<_>>());
}

/// See `Destination::path`.
fn path_on_server(sent: &RequestDoc, scope: &Environment) -> String {
    let mut named = vars_with_names(scope, |name| format!("{{{{{name}}}}}"));
    let written = sent.url_with_path_values().concat();
    fix_dynamic(&mut named, &[written.as_str()]);
    let url = filled_url(sent, |text| substitute(text, &named)).map_or_else(|_| substitute(&written, &named), |(url, _)| url);
    let address = url.trim().split(['?', '#']).next().unwrap_or_default();
    let behind_scheme = address.split_once("://").map_or(address, |(_, rest)| rest);
    let path = behind_scheme.find(['/', '\\']).map_or("", |at| &behind_scheme[at..]);
    // As the wire has it: `/a/../b` is `/b`.
    Url::parse(&format!("http://server{path}")).map_or_else(|_| path.to_string(), |url| url.path().to_string())
}

/// See `Destination::hosts`.
fn host_headers(sent: &RequestDoc, scope: &Environment) -> Vec<String> {
    let mut rows: Vec<(&str, &str)> = enabled(&sent.headers).map(|row| (row.key.as_str(), row.value.as_str())).collect();
    if let AuthConfig::ApiKey { key, value, in_query: false } = &sent.auth {
        rows.push((key.as_str(), value.as_str()));
    }
    let mut named = vars_with_names(scope, |name| format!("{{{{{name}}}}}"));
    let texts: Vec<&str> = rows.iter().flat_map(|(key, value)| [*key, *value]).collect();
    fix_dynamic(&mut named, &texts);
    let own = rows.iter().filter(|(key, _)| substitute(key, &named).trim().eq_ignore_ascii_case("host"));
    own.map(|(_, value)| substitute(value, &named).trim().to_ascii_lowercase()).collect()
}

impl Destination {
    /// `sent` has what it inherits written out; `scope` = all the variables it is sent with.
    pub fn of(sent: &RequestDoc, inherited: &Inherited, scope: &Environment, environment: Option<&str>) -> Self {
        let proxy = if let ProxySetting::Url { url } = &sent.settings.proxy { url.as_str() } else { "" };
        let mut vars: VarMap = scope.vars();
        fix_dynamic(&mut vars, &[sent.url.as_str(), proxy]);
        let place = |text: &str| wire_origin(text, &vars).map_or_else(|| (origin(&substitute(text, &vars)), false), |origin| (origin, true));
        let (origin, known) = place(&sent.url);
        let proxy = if proxy.is_empty() { String::new() } else { place(proxy).0 };
        Self { environment: environment.map(fold).filter(|_| known), origin, proxy, variables: used_variables(sent, inherited), known, path: path_on_server(sent, scope), hosts: host_headers(sent, scope) }
    }

    /// What a yes to a capture covers of it.
    pub fn address(&self) -> impl Serialize {
        (self.environment.clone(), self.origin.clone(), self.proxy.clone(), self.path.clone(), self.hosts.clone())
    }

    /// The server and the proxy, as far as they are known.
    pub fn addresses(&self) -> Vec<&str> {
        [self.origin.as_str()].into_iter().filter(|_| self.known).chain([self.proxy.as_str()].into_iter().filter(|proxy| !proxy.is_empty())).collect()
    }

    /// Whether both go to the same server on the same way.
    pub fn same_place(&self, other: &Self) -> bool {
        (&self.origin, &self.proxy) == (&other.origin, &other.proxy)
    }
}

/// Where one request goes, with the words for it.
pub(crate) struct Place {
    pub key: Destination,
    /// As the user may read it: secrets by name.
    pub shown: String,
    pub environment: Option<String>,
}

impl Place {
    /// Without the folder variables, which count for value panels only.
    pub fn of_server(self) -> Self {
        Self { key: Destination { variables: Vec::new(), ..self.key }, ..self }
    }
}

/// For `environments`, each on its own, also those that give the request no address.
pub(crate) fn all_places<'a>(sent: &RequestDoc, inherited: &Inherited, environments: impl IntoIterator<Item = Option<&'a Environment>>) -> Vec<Place> {
    let place = |environment: Option<&Environment>| {
        let name = environment.map(|environment| environment.name.as_str());
        let shown = AddressScope::new(inherited.clone(), environment);
        Place { key: Destination::of(sent, inherited, &inherited.scope(environment), name), shown: named_origin(&shown.address(sent)), environment: name.map(String::from) }
    };
    environments.into_iter().map(place).collect()
}

/// An environment that gives the request no address counts only when none does: nothing can be sent with it, and
/// once it gets one that is a new destination.
pub(crate) fn places<'a>(sent: &RequestDoc, inherited: &Inherited, environments: impl IntoIterator<Item = Option<&'a Environment>>) -> Vec<Place> {
    let mut all = all_places(sent, inherited, environments);
    if all.iter().any(|place| place.key.known) {
        all.retain(|place| place.key.known);
    }
    all
}

/// `host:port` of the servers and proxies of `places`.
pub(crate) fn hosts_of_places<'a>(places: impl IntoIterator<Item = &'a Place>) -> Vec<String> {
    let addresses = places.into_iter().flat_map(|place| place.key.addresses()).filter_map(|address| Url::parse(address).ok());
    addresses.filter_map(|url| Some(format!("{}:{}", url.host_str()?, url.port_or_known_default()?))).collect()
}

/// For a capture into the environment: with each of `environments`, without one only when there is none.
pub(crate) fn with_each(environments: &[Environment]) -> Vec<Option<&Environment>> {
    if environments.is_empty() { vec![None] } else { environments.iter().map(Some).collect() }
}

/// "https://api.test with dev, prod" per address, for what is asked about.
pub(crate) fn place_texts<'a>(places: impl IntoIterator<Item = &'a Place>) -> Vec<String> {
    let mut by_address: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for place in places {
        let names = by_address.entry(&place.shown).or_default();
        let name = place.environment.as_deref().unwrap_or("no environment");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    by_address.into_iter().map(|(address, names)| format!("{} with {}", if address.is_empty() { "(no address)" } else { address }, names.join(", "))).collect()
}
