//! The one-line "this is what will be sent" URL under the URL box. It is given the non-secret
//! variables only, so a secret can never get into it: every other `{{name}}` stays as written.

use crate::request_model::{AuthConfig, RequestDoc};
use crate::url_path_variables::{UrlPart, url_parts};
use crate::url_query_codec::{encode_component, split_url_query};
use crate::variable_substitution::{VarMap, substitute, tokens};

/// Percent-encodes a query component but keeps the `{{variables}}` still in it readable.
pub(crate) fn encode_keeping_variables(text: &str) -> String {
    let mut out = String::new();
    let mut done = 0;
    for (range, _) in tokens(text) {
        out.push_str(&encode_component(&text[done..range.start]));
        out.push_str(&text[range.clone()]);
        done = range.end;
    }
    out.push_str(&encode_component(&text[done..]));
    out
}

/// URL with the enabled params (and an API key sent in the query) appended, as the sender does.
pub fn preview_url(doc: &RequestDoc, public: &VarMap) -> String {
    // A query still being typed in the URL box counts as params.
    let (base, typed) = split_url_query(doc.url.trim());
    let part = |part: &UrlPart| match part {
        UrlPart::Text(text) => substitute(text, public),
        UrlPart::Variable { row: Some(row), .. } if !row.value.trim().is_empty() => encode_keeping_variables(&substitute(&row.value, public)),
        UrlPart::Variable { name, .. } => format!(":{name}"),
    };
    // Not those of a WebSocket, which has none.
    let rows = if doc.settings.websocket { None } else { Some(&doc.path_variables) };
    let filled = rows.map_or_else(|| substitute(&base, public), |rows| url_parts(&base, rows).iter().map(part).collect());
    let mut url = filled.trim().to_string();
    if url.is_empty() {
        return url;
    }
    // Schemeless URLs are sent as http; a leading variable may well carry the scheme.
    if !url.contains("://") && !url.starts_with("{{") {
        url = format!("http://{url}");
    }
    let mut query: Vec<(String, String)> = doc
        .params
        .iter()
        .chain(&typed)
        .filter(|row| row.enabled)
        .map(|row| (substitute(&row.key, public).trim().to_string(), substitute(&row.value, public)))
        .collect();
    if let AuthConfig::ApiKey { key, value, in_query: true } = &doc.auth {
        query.push((substitute(key, public).trim().to_string(), substitute(value, public)));
    }
    let added: Vec<String> = query.iter().filter(|(k, _)| !k.is_empty()).map(|(k, v)| format!("{}={}", encode_keeping_variables(k), encode_keeping_variables(v))).collect();
    if !added.is_empty() {
        let joint = if url.contains('?') { "&" } else { "?" };
        url = format!("{url}{joint}{}", added.join("&"));
    }
    url
}
