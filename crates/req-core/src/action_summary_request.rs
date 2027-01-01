//! The difference between a saved request and what an agent wants to save, section by section. A new request
//! is compared with an empty one, so the same sections show as added.

use crate::action_summary::{SummaryPlace, SummaryWriter};
use crate::action_summary_rows::{assertions, auth_text, captures, rows, without_password};
use crate::action_summary_hooks::{hooks, skipped};
use crate::action_summary_addresses::describe_saved_request;
use crate::approvals_inbox_captures::has_store;
use crate::item_path::ItemPath;
use crate::json_body_text::format_json;
use crate::request_address::{AddressScope, named_origin};
use crate::request_model::{PartKind, RequestBody, RequestDoc};
use crate::request_settings::{ProxySetting, RequestSettings};
use crate::trusted_collection_store::TrustedCollection;
use serde_json::{Value, json};

const MAX_BODY_LINES: usize = 12;

/// The kind of a body and its text as lines.
fn body_text(body: &RequestBody) -> (String, String) {
    let lines = |rows: Vec<String>| rows.join("\n");
    match body {
        RequestBody::None => ("none".into(), String::new()),
        RequestBody::Raw { content_type, text } => {
            // One long line of JSON would show as wholly changed.
            let text = format_json(text).unwrap_or_else(|_| text.clone());
            (if content_type.is_empty() { "text".into() } else { content_type.clone() }, text)
        }
        RequestBody::Form { fields } => ("form".into(), lines(fields.iter().map(|f| format!("{}={}{}", f.key, f.value, if f.enabled { "" } else { " (off)" })).collect())),
        RequestBody::Multipart { parts } => {
            let part = |p: &crate::request_model::MultipartPart| format!("{}={}{}{}", p.key, if p.kind == PartKind::File { "file " } else { "" }, p.value, if p.enabled { "" } else { " (off)" });
            ("multipart form".into(), lines(parts.iter().map(part).collect()))
        }
        RequestBody::Binary { path, .. } => ("file".into(), path.clone()),
        RequestBody::Graphql { query, variables, operation_name } => ("GraphQL".into(), format!("{query}\n{variables}\n{operation_name}").trim_end().to_string()),
    }
}

/// Of the text as saved; the size of a file is not known here.
fn body_size(body: &RequestBody) -> String {
    let bytes = match body {
        RequestBody::None | RequestBody::Binary { .. } => return String::new(),
        RequestBody::Raw { text, .. } => text.len(),
        other => body_text(other).1.len(),
    };
    if bytes < 1024 { format!(", {bytes} bytes") } else { format!(", {:.1} KB", bytes as f64 / 1024.) }
}

fn body(w: &mut SummaryWriter, before: &RequestBody, after: &RequestBody) {
    if before == after {
        return;
    }
    let ((old_kind, old), (new_kind, new)) = (body_text(before), body_text(after));
    w.say("Body", format!("{old_kind}{} → {new_kind}{}", body_size(before), body_size(after)));
    let known = before.file_paths();
    for file in after.file_paths().into_iter().filter(|file| !file.is_empty() && !known.contains(file)) {
        w.say("Sends file", file);
    }
    w.text_diff("Body", &old, &new, MAX_BODY_LINES);
}

fn setting_text(value: &Value) -> String {
    match value {
        Value::Bool(on) => (if *on { "on" } else { "off" }).into(),
        Value::Null => "default".into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn settings(w: &mut SummaryWriter, before: &RequestSettings, after: &RequestSettings) {
    if before.verify_tls && !after.verify_tls {
        w.warn("TLS", "verification turned off: anybody on the way can pose as the server");
    } else if before.verify_tls != after.verify_tls {
        w.say("TLS", "verification turned on");
    }
    if before.proxy != after.proxy {
        match &after.proxy {
            ProxySetting::Url { url } => w.warn("Proxy", format!("everything goes through {}", without_password(url))),
            ProxySetting::None => w.say("Proxy", "none"),
            ProxySetting::System => w.say("Proxy", "that of Windows"),
        }
    }
    let (old, new) = (json!(before), json!(after));
    let mut names: Vec<&String> = [&old, &new].into_iter().filter_map(Value::as_object).flat_map(|map| map.keys()).filter(|key| !["verify_tls", "proxy"].contains(&key.as_str())).collect();
    names.sort();
    names.dedup();
    let changed: Vec<String> = names.into_iter().filter(|name| old[name.as_str()] != new[name.as_str()]).map(|name| format!("{} {} → {}", name.replace('_', " "), setting_text(&old[name.as_str()]), setting_text(&new[name.as_str()]))).collect();
    if !changed.is_empty() {
        w.say("Settings", changed.join(", "));
    }
}

/// Returns the new address when it was warned about.
fn address_line(w: &mut SummaryWriter, scope: &AddressScope, before: Option<&RequestDoc>, after: &RequestDoc) -> Option<String> {
    let place = |doc: &RequestDoc| Some(named_origin(&scope.address(doc))).filter(|origin| !origin.is_empty()).unwrap_or_else(|| "(no address)".into());
    let new = place(after);
    match before.map(place) {
        None => w.say("Goes to", &new),
        Some(old) if old != new => {
            w.warn("Goes to", format!("{new} instead of {old}"));
            return Some(new);
        }
        Some(_) => {}
    }
    None
}

/// Of a request, a folder or a collection.
pub(crate) fn description(w: &mut SummaryWriter, before: &str, after: &str) {
    if before != after {
        w.say("Description", if after.is_empty() { "removed" } else { "changed" });
        w.text_diff("Description", before, after, MAX_BODY_LINES);
    }
}

pub(crate) fn describe_request(w: &mut SummaryWriter, place: SummaryPlace, path: &ItemPath, before: Option<&RequestDoc>, after: &RequestDoc) {
    let scope = AddressScope::of_agent(place, path);
    let empty = RequestDoc { auth: after.auth.clone(), ..Default::default() };
    let old = before.unwrap_or(&empty);
    let url = |doc: &RequestDoc| without_password(doc.url.trim());
    if before.is_none() {
        w.say("New request", format!("{} {}", after.method, url(after)));
        w.say("Auth", auth_text(&after.auth));
    } else {
        if old.method != after.method {
            w.change("Method", &old.method, &after.method);
        }
        if old.url.trim() != after.url.trim() {
            w.change("URL", &url(old), &url(after));
        }
    }
    let shown = address_line(w, &scope, before, after);
    if let Some(before) = before {
        describe_saved_request(w, place, path, before, after, shown.as_deref());
    }
    rows(w, "Path variables", &old.path_variables, &after.path_variables);
    rows(w, "Params", &old.params, &after.params);
    rows(w, "Headers", &old.headers, &after.headers);
    body(w, &old.body, &after.body);
    if old.auth != after.auth {
        w.change("Auth", &auth_text(&old.auth), &auth_text(&after.auth));
    }
    let has_secret = |name: &str| {
        let known = path.parent().is_some() && has_store(place.ws, path.collection()).unwrap_or(false);
        // One that cannot be read may hold it.
        known && TrustedCollection::open(place.ws, path.collection()).map_or(true, |trusted| trusted.has_secret(name))
    };
    captures(w, &old.captures, &after.captures, has_secret);
    assertions(w, &old.assertions, &after.assertions);
    settings(w, &old.settings, &after.settings);
    hooks(w, &old.hooks, &after.hooks);
    skipped(w, &old.skip_inherited, &after.skip_inherited);
    if old.run != after.run {
        let only_if = after.run.only_if.as_ref().map(|condition| format!("only if {} {}", condition.variable, condition.equals.as_ref().map_or_else(|| "has a value".to_string(), |value| format!("is {value}"))));
        w.say("In runs", if after.run.skip { "skipped".into() } else { only_if.unwrap_or_else(|| "always sent".into()) });
    }
    description(w, &old.docs, &after.docs);
    if w.is_empty() {
        w.say("Change", "none: the request is like this already");
    }
}
