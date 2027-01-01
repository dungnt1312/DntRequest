//! How the partial request object an AI writes is merged into a `RequestDoc`, and what a tool may
//! not put into one.

use crate::api_tool_hooks::{patched_hooks, refuse_skipping};
use crate::api_tool_row_lists::{written_body, written_rows, written_settings};
use crate::request_assertions::{Assertion, MAX_AGENT_ASSERTIONS};
use crate::request_captures::{Capture, MAX_CAPTURES};
use crate::request_file_access::is_workspace_relative;
use crate::request_model::RequestDoc;
use crate::request_settings::ProxySetting;
use crate::url_path_variables::path_variable_names;
use crate::url_query_codec::split_url_query;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;

const FIELDS: [&str; 13] = ["hooks", "method", "url", "path_variables", "params", "headers", "body", "auth", "docs", "settings", "captures", "assertions", "run"];

/// A tool names files of the workspace only, and never switches certificate checks off or names a proxy. What the
/// user already put into the request stays.
fn ensure_allowed(base: &RequestDoc, doc: &RequestDoc) -> Result<()> {
    let known = base.body.file_paths();
    for path in doc.body.file_paths() {
        ensure!(path.is_empty() || is_workspace_relative(path) || known.contains(&path), "a tool can only send files inside the workspace folder, by relative path; the user can choose \"{path}\" in the app");
    }
    ensure!(doc.settings.verify_tls || !base.settings.verify_tls, "only the user can turn certificate checks off, in the app");
    let names_proxy = matches!(doc.settings.proxy, ProxySetting::Url { .. }) && doc.settings.proxy != base.settings.proxy;
    ensure!(!names_proxy, "only the user can name a proxy, in the app");
    ensure!(doc.captures.len() <= MAX_CAPTURES, "a request can have at most {MAX_CAPTURES} captures");
    ensure!(doc.assertions.len() <= MAX_AGENT_ASSERTIONS || doc.assertions == base.assertions, "a tool can give a request at most {MAX_AGENT_ASSERTIONS} assertions");
    // Said now rather than when it runs.
    doc.captures.iter().try_for_each(Capture::validate)?;
    doc.assertions.iter().try_for_each(Assertion::validate)?;
    Ok(())
}

/// `base` with the fields present in `patch` replaced. A query typed into the URL moves to
/// `params` (unless those are given too), since the sender appends `params` to the URL.
pub(crate) fn patched_request(base: RequestDoc, patch: &Value) -> Result<RequestDoc> {
    let patch = patch.as_object().ok_or_else(|| anyhow!("\"request\" must be a JSON object"))?;
    let mut merged = serde_json::to_value(&base)?;
    for (key, value) in patch {
        // The former name of `docs` still works.
        let key = if key == "description" { "docs" } else { key.as_str() };
        refuse_skipping(key)?;
        ensure!(FIELDS.contains(&key), "invalid field in request: \"{key}\"");
        merged[key] = match key {
            "hooks" => serde_json::to_value(patched_hooks(&base.hooks, value)?)?,
            "params" | "headers" | "path_variables" => written_rows(key, value, &merged[key])?,
            "body" => written_body(value, &merged[key])?,
            "settings" => written_settings(value, &merged[key]),
            _ => value.clone(),
        };
    }
    let mut doc: RequestDoc = serde_json::from_value(merged).context("the request has an invalid format")?;
    ensure_allowed(&base, &doc)?;
    doc.method = doc.method.trim().to_ascii_uppercase();
    if doc.method.is_empty() {
        doc.method = "GET".into();
    }
    if patch.contains_key("url") && !patch.contains_key("params") {
        let (url, params) = split_url_query(&doc.url);
        if !params.is_empty() {
            (doc.url, doc.params) = (url, params);
        }
    }
    // Those of the request before go with their segment; one the tool names must be there.
    let names = path_variable_names(&doc.url);
    if patch.contains_key("path_variables")
        && let Some(row) = doc.path_variables.iter().find(|row| !names.contains(&row.key.as_str()))
    {
        bail!("the path of the URL has no \":{}\", so `path_variables` cannot fill it in", row.key);
    }
    Ok(doc.with_path_variables_of_url())
}
