//! The last look at a request of an agent, as it goes out: the URL parser, the header names and hooks can make a short
//! secret of text that held none when `literal_request_secrets` looked at the template.

use crate::egress_guard::basic_pair;
use crate::environment_store::Environment;
use crate::hook_engine_types::{HookBody, HookReads, HookRequest};
use crate::http_request_resolve::resolve_request;
use crate::http_request_sender::ResolvedRequest;
use crate::request_model::{RequestBody, RequestDoc};
use crate::secret_mask::SecretSet;
use crate::secret_mask_guesses::Held;
use crate::send_record_request::{secrets_in, templates};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// What takes the place of a secret to see what is left without it: valid as a host, a part of one, a port and a header
/// name. Two, as one could make a secret with its neighbours.
const PROBES: [&str; 2] = ["1", "2"];

/// Secrets, by `Needle::value`, with their names.
type Names = BTreeMap<u64, String>;

fn short_secrets(known: &SecretSet, texts: &[String]) -> Names {
    texts.iter().flat_map(|text| known.short_secrets_in(text)).map(|(value, (_, name))| (value, name.to_string())).collect()
}

fn all_secrets(known: &SecretSet, texts: &[String]) -> Names {
    texts.iter().flat_map(|text| known.secrets_held_in(text)).map(|(value, (_, name))| (value, name.to_string())).collect()
}

/// What the hooks of a send had to work with.
pub(crate) struct HookSources<'a> {
    pub reads: &'a HookReads,
    /// See `HookTrail::answers`.
    pub answers: &'a BTreeSet<String>,
    pub scripts: &'a [String],
}

/// A header as HTTP/2 and this client write it: the name without capitals.
fn header_line(name: &str, value: &str) -> String {
    format!("{}: {value}", name.to_ascii_lowercase())
}

/// The parts of `request` that differ from its template. The body is sent as the template has it.
fn changed_by_the_sender(request: &ResolvedRequest) -> Vec<String> {
    let headers = request.headers.iter().filter_map(|(name, value)| match name.to_ascii_lowercase().as_str() {
        // Names the app writes itself. Of a Basic pair the encoded text counts.
        "content-type" => None,
        "authorization" => value.split_once(' ').map(|(_, value)| value.to_string()),
        _ => Some(header_line(name, value)),
    });
    [request.url.clone()].into_iter().chain(headers).collect()
}

fn without_text(value: &Value, change: &impl Fn(&str) -> String) -> Value {
    match value {
        Value::String(text) => change(text).into(),
        Value::Array(items) => items.iter().map(|item| without_text(item, change)).collect(),
        Value::Object(map) => map.iter().map(|(key, item)| (key.clone(), without_text(item, change))).collect(),
        other => other.clone(),
    }
}

/// Name of a short secret in `real`, which is `doc` with the variables of `scope`, that did not get there by its name.
pub(crate) fn guess_in_resolved(doc: &RequestDoc, scope: &Environment, real: &ResolvedRequest, known: &SecretSet) -> Option<String> {
    let found = short_secrets(known, &changed_by_the_sender(real));
    if found.is_empty() {
        return None;
    }
    let (doc, vars) = (RequestDoc { body: RequestBody::None, ..doc.clone() }, scope.vars());
    // A saved text may hold one as a whole; one that the agent wrote into the call never gets here (`guessed_secret`).
    let template = serde_json::to_value(&doc).unwrap_or_default();
    let held: Vec<(&String, Held)> = vars.iter().map(|(name, value)| (name, known.short_secrets_in(value))).collect();
    // One secret at a time: a variable that holds one may be a piece of another.
    let is_left = |secret: &u64, probe: &str| {
        // Without the variables that hold it: if it is still there, it was made of something else.
        let mut without = vars.clone();
        held.iter().filter(|(_, held)| held.contains_key(secret)).for_each(|(name, _)| _ = without.insert(name.to_string(), probe.to_string()));
        let doc = serde_json::from_value(without_text(&template, &|text| known.without(text, *secret, probe))).unwrap_or_else(|_| doc.clone());
        resolve_request(&doc, &without).is_ok_and(|request| short_secrets(known, &changed_by_the_sender(&request)).contains_key(secret))
    };
    found.into_iter().find(|(secret, _)| PROBES.iter().all(|probe| is_left(secret, probe))).map(|(_, name)| name)
}

/// The texts of `after` that a hook changed, each with what stood there before.
fn changed_by_hooks(before: &HookRequest, after: &HookRequest) -> Vec<(String, String)> {
    let headers_named = |wanted: &str| before.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(name, value)| header_text(name, value)).collect::<Vec<_>>().join("\n");
    let body = |request: &HookRequest| if let HookBody::Text(text) = &request.body { text.clone() } else { String::new() };
    let mut changed = vec![(before.method.clone(), after.method.clone()), (before.url.clone(), after.url.clone()), (body(before), body(after))];
    changed.extend(after.headers.iter().filter(|row| !before.headers.contains(row)).map(|(name, value)| (headers_named(name), header_text(name, value))));
    changed.retain(|(old, new)| old != new);
    changed
}

fn header_text(name: &str, value: &str) -> String {
    [Some(header_line(name, value)), basic_pair(value)].into_iter().flatten().collect::<Vec<_>>().join("\n")
}

/// What the hooks may have put into the request without making a guess: the variables they asked for, the secrets of the
/// request in what they read of it, their signatures, and text of the scripts, which the user has read. `named`: what the
/// hooks were given to name what they read.
fn known_to_hooks(doc: &RequestDoc, scope: &Environment, reads: &HookReads, scripts: &[String], named: &SecretSet) -> Vec<String> {
    let vars = scope.vars();
    // By the whole value: a secret may hold another one, which was all the hook read.
    let was_read = |name: &String| vars.get(name).and_then(|value| named.name_of(value)).is_some_and(|name| reads.secrets.contains(name));
    let carried = secrets_in(&templates(doc), scope).into_iter().filter(was_read);
    let read = reads.read.iter().map(|name| name.trim().to_string());
    read.chain(carried).filter_map(|name| vars.get(&name).cloned()).chain(reads.derived.iter().cloned()).chain(scripts.iter().cloned()).collect()
}

/// Name of a secret that hooks put into the request, made of something else than itself. One that was there
/// before may stay, but not become more.
pub(crate) fn guess_made_by_hooks(doc: &RequestDoc, scope: &Environment, sources: &HookSources, (before, after): (&HookRequest, &HookRequest), known: &SecretSet, named: impl FnOnce() -> SecretSet) -> Option<String> {
    let mut found = Names::new();
    for (old, new) in changed_by_hooks(before, after) {
        let old = known.secrets_held_in(&old);
        let more = known.secrets_held_in(&new).into_iter().filter(|(value, (times, _))| old.get(value).is_none_or(|(before, _)| times > before));
        found.extend(more.map(|(value, (_, name))| (value, name.to_string())));
    }
    unexplained(doc, scope, sources, found, known, named)
}

/// Name of a secret in `texts`, which a hook wants to write or to send, that is made of something else than itself.
pub(crate) fn guess_handed_over(doc: &RequestDoc, scope: &Environment, sources: &HookSources, texts: &[String], known: &SecretSet, named: impl FnOnce() -> SecretSet) -> Option<String> {
    unexplained(doc, scope, sources, all_secrets(known, texts), known, named)
}

/// A long secret may also come from any answer the hooks read: nobody finds one by letting a server repeat pieces.
fn unexplained(doc: &RequestDoc, scope: &Environment, sources: &HookSources, found: Names, known: &SecretSet, named: impl FnOnce() -> SecretSet) -> Option<String> {
    if found.is_empty() {
        return None;
    }
    let named = named();
    let HookSources { reads, answers, scripts } = sources;
    let explained: BTreeSet<u64> = all_secrets(known, &known_to_hooks(doc, scope, reads, scripts, &named)).into_keys().collect();
    let was_found = |value: u64| [known, &named].iter().any(|all| all.names_of_long(value).into_iter().any(|name| reads.secrets.contains(name) || answers.contains(name)));
    found.into_iter().find(|(value, _)| !explained.contains(value) && !was_found(*value)).map(|(_, name)| name)
}
