//! One request as a Postman v2.1 item: the reverse of `postman_collection_request`.

use crate::request_model::{AuthConfig, KeyValue, PartKind, RequestBody, RequestDoc};
use crate::request_payload::BodyFileRef;
use crate::resolved_url_preview::encode_keeping_variables;
use crate::request_file_access::is_workspace_relative;
use serde_json::{Map, Value, json};

/// `None` = nothing to write: Postman inherits when there is no `auth`.
pub(crate) fn auth_json(auth: &AuthConfig) -> Option<Value> {
    let fields = |rows: &[(&str, &str)]| Value::Array(rows.iter().map(|(key, value)| json!({"key": key, "value": value, "type": "string"})).collect());
    Some(match auth {
        AuthConfig::Inherit => return None,
        AuthConfig::None => json!({"type": "noauth"}),
        AuthConfig::Oauth2 => json!({"type": "oauth2", "oauth2": fields(&[("accessToken", "{{oauth_access_token}}"), ("addTokenTo", "header")])}),
        AuthConfig::Bearer { token } => json!({"type": "bearer", "bearer": fields(&[("token", token)])}),
        AuthConfig::Basic { username, password } => json!({"type": "basic", "basic": fields(&[("username", username), ("password", password)])}),
        AuthConfig::ApiKey { key, value, in_query } => json!({"type": "apikey", "apikey": fields(&[("key", key), ("value", value), ("in", if *in_query { "query" } else { "header" })])}),
    })
}

fn row_json(row: &KeyValue, encode: bool) -> Value {
    let text = |text: &str| if encode { encode_keeping_variables(text) } else { text.to_string() };
    let mut out = json!({"key": text(&row.key), "value": text(&row.value)});
    finish(&mut out, row.enabled, &row.description);
    out
}

fn finish(row: &mut Value, enabled: bool, description: &str) {
    if !enabled {
        row["disabled"] = json!(true);
    }
    if !description.is_empty() {
        row["description"] = json!(description);
    }
}

/// The address with its parts, which Postman shows, and the whole text, which it sends.
fn url_json(doc: &RequestDoc) -> Value {
    let query: Vec<Value> = doc.params.iter().map(|row| row_json(row, true)).collect();
    let sent: Vec<String> = query.iter().filter(|row| row["disabled"] != true).map(|row| format!("{}={}", row["key"].as_str().unwrap_or_default(), row["value"].as_str().unwrap_or_default())).collect();
    let mut url = Map::new();
    url.insert("raw".into(), json!(if sent.is_empty() { doc.url.clone() } else { format!("{}?{}", doc.url, sent.join("&")) }));
    let (protocol, rest) = doc.url.split_once("://").map_or((None, doc.url.as_str()), |(scheme, rest)| (Some(scheme), rest));
    if let Some(protocol) = protocol {
        url.insert("protocol".into(), json!(protocol));
    }
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    // A dot inside `{{a.b}}` separates nothing.
    let host = if host.contains("{{") { vec![host] } else { host.split('.').collect() };
    url.insert("host".into(), json!(host));
    if !path.is_empty() {
        url.insert("path".into(), json!(path.split('/').collect::<Vec<_>>()));
    }
    if !doc.path_variables.is_empty() {
        let variable = |row: &KeyValue| {
            let mut out = json!({"key": row.key, "value": encode_keeping_variables(&row.value)});
            finish(&mut out, true, &row.description);
            out
        };
        url.insert("variable".into(), doc.path_variables.iter().map(variable).collect());
    }
    if !query.is_empty() {
        url.insert("query".into(), Value::Array(query));
    }
    Value::Object(url)
}

/// A path outside the workspace tells about this machine only: the name is enough.
fn file_source(path: &str) -> Value {
    if path.is_empty() {
        Value::Null
    } else if is_workspace_relative(path) {
        json!(path)
    } else {
        json!(BodyFileRef::new(path).file_name())
    }
}

/// The body, and the `Content-Type` header it needs when Postman has no name for that type.
fn body_json(body: &RequestBody) -> (Option<Value>, Option<String>) {
    let body = match body {
        RequestBody::None => return (None, None),
        RequestBody::Raw { content_type, text } => {
            let language = match content_type.split(';').next().unwrap_or_default().trim() {
                "application/json" => "json",
                "application/xml" => "xml",
                "text/html" => "html",
                "application/javascript" => "javascript",
                _ => "text",
            };
            let header = (!["application/json", "application/xml", "text/html", "application/javascript", "text/plain", ""].contains(&content_type.as_str())).then(|| content_type.clone());
            return (Some(json!({"mode": "raw", "raw": text, "options": {"raw": {"language": language}}})), header);
        }
        RequestBody::Form { fields } => json!({"mode": "urlencoded", "urlencoded": fields.iter().map(|row| row_json(row, false)).collect::<Vec<_>>()}),
        RequestBody::Multipart { parts } => {
            let rows = parts.iter().map(|part| {
                let mut row = match part.kind {
                    PartKind::Text => json!({"key": part.key, "type": "text", "value": part.value}),
                    PartKind::File => json!({"key": part.key, "type": "file", "src": file_source(&part.value)}),
                };
                if !part.content_type.is_empty() {
                    row["contentType"] = json!(part.content_type);
                }
                finish(&mut row, part.enabled, &part.description);
                row
            });
            json!({"mode": "formdata", "formdata": rows.collect::<Vec<_>>()})
        }
        RequestBody::Graphql { query, variables, operation_name } => json!({"mode": "graphql", "graphql": {"query": query, "variables": variables, "operationName": operation_name}}),
        RequestBody::Binary { path, content_type } => return (Some(json!({"mode": "file", "file": {"src": file_source(path)}})), Some(content_type.clone()).filter(|t| !t.is_empty())),
    };
    (Some(body), None)
}

pub(crate) fn request_json(name: &str, doc: &RequestDoc) -> Value {
    let (body, content_type) = body_json(&doc.body);
    let mut headers: Vec<Value> = doc.headers.iter().map(|row| row_json(row, false)).collect();
    if let Some(content_type) = content_type.filter(|_| !doc.headers.iter().any(|h| h.enabled && h.key.eq_ignore_ascii_case("content-type"))) {
        headers.push(json!({"key": "Content-Type", "value": content_type}));
    }
    let mut request = json!({"method": doc.method, "header": headers, "url": url_json(doc)});
    if let Some(auth) = auth_json(&doc.auth) {
        request["auth"] = auth;
    }
    if let Some(body) = body {
        request["body"] = body;
    }
    if !doc.docs.is_empty() {
        request["description"] = json!(doc.docs);
    }
    json!({"name": name, "request": request, "response": []})
}
