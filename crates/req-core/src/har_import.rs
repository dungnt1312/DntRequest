//! A HAR file (requests recorded by a browser): one folder per host, each call once. Such a file is
//! full of live sessions: cookies are dropped, other credentials go to the vault on writing.

use crate::folder_settings::FolderSettings;
use crate::imported_collection::{ImportedCollection, ImportedItem};
use crate::postman_collection_auth::scalar_text;
use crate::request_model::{KeyValue, MultipartPart, RequestBody, RequestDoc};
use crate::url_query_codec::{decode_component, split_url_query};
use anyhow::{Context, Result};
use reqwest::Url;
use serde_json::Value;
use std::collections::HashSet;

/// Written by the browser or the sender itself.
const BROWSER_HEADERS: [&str; 14] = [
    "host", "connection", "content-length", "accept-encoding", "user-agent", "referer", "origin", "pragma", "cache-control", "cookie", "priority", "dnt", "upgrade-insecure-requests", "accept-language",
];
/// What a page loads around its API calls.
const PAGE_PARTS: [&str; 6] = ["image", "font", "stylesheet", "script", "media", "document"];

pub(crate) fn is_har(json: &Value) -> bool {
    json["log"]["entries"].is_array()
}

fn rows(list: &Value) -> Vec<KeyValue> {
    list.as_array().into_iter().flatten().map(|row| KeyValue::new(scalar_text(&row["name"]), scalar_text(&row["value"]))).collect()
}

fn body(post: &Value) -> RequestBody {
    let kind = post["mimeType"].as_str().unwrap_or_default();
    let params = post["params"].as_array().is_some_and(|p| !p.is_empty());
    if kind.starts_with("application/x-www-form-urlencoded") && params {
        // Values are recorded as sent.
        let decode = |text: String| decode_component(&text).unwrap_or(text);
        return RequestBody::Form { fields: rows(&post["params"]).into_iter().map(|r| KeyValue::new(decode(r.key), decode(r.value))).collect() };
    }
    if kind.starts_with("multipart/form-data") {
        let part = |part: &Value| {
            let name = scalar_text(&part["name"]);
            if part["fileName"].is_string() { MultipartPart::file(name, "") } else { MultipartPart::text(name, scalar_text(&part["value"])) }
        };
        return RequestBody::Multipart { parts: post["params"].as_array().into_iter().flatten().map(part).collect() };
    }
    let text = scalar_text(&post["text"]);
    if text.is_empty() { RequestBody::None } else { RequestBody::Raw { content_type: if kind.is_empty() { "text/plain".into() } else { kind.into() }, text } }
}

pub(crate) fn read_har(json: &Value) -> Result<ImportedCollection> {
    let entries = json["log"]["entries"].as_array().context("the HAR file has no entries")?;
    let mut folders: Vec<(String, Vec<ImportedItem>)> = Vec::new();
    let mut seen = HashSet::new();
    let (mut repeated, mut page_parts, mut cookies) = (0, 0, 0);
    let mut skipped = Vec::new();
    for entry in entries {
        let request = &entry["request"];
        let address = request["url"].as_str().unwrap_or_default();
        let Some(url) = Url::parse(address).ok().filter(|u| matches!(u.scheme(), "http" | "https")) else {
            // The address may hold a token, so only its start is shown.
            skipped.push(format!("Not an HTTP request: {}…", address.chars().take(20).collect::<String>()));
            continue;
        };
        if entry["_resourceType"].as_str().is_some_and(|kind| PAGE_PARTS.contains(&kind)) {
            page_parts += 1;
            continue;
        }
        let method = request["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
        if !seen.insert((method.clone(), address.to_string(), request["postData"]["text"].to_string())) {
            repeated += 1;
            continue;
        }
        let all = rows(&request["headers"]);
        cookies += usize::from(all.iter().any(|h| h.key.eq_ignore_ascii_case("cookie")));
        // `:authority` and its like are HTTP/2's own; `sec-…` belong to the browser.
        let kept = |name: &str| !name.starts_with(':') && !name.starts_with("sec-") && !BROWSER_HEADERS.contains(&name);
        let headers = all.into_iter().filter(|h| kept(&h.key.to_ascii_lowercase())).collect();
        let (base, params) = split_url_query(address);
        let doc = RequestDoc { method: method.clone(), url: base, params, headers, body: body(&request["postData"]), ..Default::default() };
        let host = url.host_str().unwrap_or("unknown host").to_string();
        let item = ImportedItem::Request { name: format!("{method} {}", url.path().trim_matches('/')), doc: Box::new(doc) };
        match folders.iter_mut().find(|(name, _)| *name == host) {
            Some((_, items)) => items.push(item),
            None => folders.push((host, vec![item])),
        }
    }
    for (count, what) in [(page_parts, "pictures, scripts and other parts of a page"), (repeated, "repeated calls"), (cookies, "requests had a Cookie header, which was dropped: the session belongs to the browser")] {
        if count > 0 {
            skipped.push(format!("{count} {what}"));
        }
    }
    let name = folders.first().map_or("HAR".to_string(), |(host, _)| format!("{host} (HAR)"));
    let items = folders.into_iter().map(|(name, items)| ImportedItem::Folder { name, settings: FolderSettings::default(), items }).collect();
    Ok(ImportedCollection { name, items, skipped, ..Default::default() })
}
