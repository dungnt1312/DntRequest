//! What a yes to a capture is bound to, as the hash the vault keeps: where the answer comes from (environment, scheme,
//! host, port, path without query), where in it the value is taken, and the variable it goes to. Whatever else of the
//! request changes (body, headers, query, sign-in, notes, checks) leaves the yes alone, so an agent can work on a request
//! without asking again after each edit. What decides which server answers is part of "where": a `Host` header of its own, the
//! proxy the request names and whether its certificate is checked. No agent can change the last two, a file from somebody else can.

use crate::capture_approvals::sent_part;
use crate::request_captures::Capture;
use crate::request_destination::{Destination, Place};
use crate::request_model::RequestDoc;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const VERSION: &str = "capture-yes-2";

fn hash(value: &impl Serialize) -> String {
    // Plain data without maps of other keys than text: this cannot fail.
    let text = serde_json::to_string(value).unwrap_or_default();
    Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Source and variable. One that was switched off was never confirmed as running, so that counts as well.
fn rule(capture: &Capture) -> impl Serialize {
    (capture.from, capture.path.trim().to_string(), capture.regex.clone(), capture.into.trim().to_string(), capture.scope, capture.enabled)
}

/// `sent` has what it inherits written out. The path of its file does not count, so it may be renamed.
pub(crate) fn capture_key(sent: &RequestDoc, capture: &Capture, destination: &Destination) -> String {
    hash(&(VERSION, destination.address(), sent.settings.verify_tls, rule(capture)))
}

/// What versions up to 0.4.0 stored: a yes to all of the request as it was sent.
fn key_of_whole_request(sent: &RequestDoc, capture: &Capture, destination: &Destination) -> String {
    hash(&(sent_part(sent), capture, destination))
}

/// Whether the vault holds a yes to `capture` for this destination.
pub(crate) fn has_yes(confirmed: &[String], sent: &RequestDoc, capture: &Capture, destination: &Destination) -> bool {
    confirmed.contains(&capture_key(sent, capture, destination)) || confirmed.contains(&key_of_whole_request(sent, capture, destination))
}

/// What a yes was to before it covered where the request goes. Keys of that kind are still in the vaults of older
/// versions; they count for nothing but the reason why a capture waits (`waiting_reason`).
pub(crate) fn content_key(sent: &RequestDoc, capture: &Capture) -> String {
    hash(&(sent_part(sent), capture))
}

/// Hash of what a yes to `captures` covers besides the servers, for the reason why they wait.
pub(crate) fn covered_content<'a>(sent: &RequestDoc, captures: impl Iterator<Item = &'a Capture>, places: &[Place]) -> String {
    // The same path with every environment, usually. One more environment is no other content.
    let paths: BTreeSet<&str> = places.iter().map(|place| place.key.path.as_str()).collect();
    let hosts: BTreeSet<&[String]> = places.iter().map(|place| place.key.hosts.as_slice()).collect();
    let rules: Vec<_> = captures.map(rule).collect();
    hash(&(paths, hosts, sent.settings.verify_tls, rules))
}
