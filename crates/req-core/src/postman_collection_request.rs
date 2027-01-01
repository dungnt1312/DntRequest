//! One Postman `request` (object, or a bare URL string) as a `RequestDoc`.

use crate::postman_collection_auth::{map_auth, scalar_text};
use crate::request_model::{KeyValue, MultipartPart, PartKind, RequestBody, RequestDoc};
use crate::url_path_variables::path_variable_rows;
use crate::url_query_codec::{decode_component, split_url_query};
use serde_json::Value;

fn rows(list: &Value) -> Vec<KeyValue> {
    let Some(list) = list.as_array() else { return Vec::new() };
    list.iter()
        .map(|row| KeyValue { key: scalar_text(&row["key"]), value: scalar_text(&row["value"]), enabled: row["disabled"] != true, description: description_text(&row["description"]) })
        .collect()
}

/// `raw` of a URL object, or rebuilt from protocol / host / path.
fn url_text(url: &Value) -> String {
    if let Some(text) = url.as_str().or_else(|| url["raw"].as_str()) {
        return text.to_string();
    }
    let join = |part: &Value, separator: &str| match part {
        Value::Array(items) => items.iter().map(scalar_text).collect::<Vec<_>>().join(separator),
        other => scalar_text(other),
    };
    let mut text = join(&url["host"], ".");
    if let Some(protocol) = url["protocol"].as_str() {
        text = format!("{protocol}://{text}");
    }
    if let Some(port) = url["port"].as_str() {
        text = format!("{text}:{port}");
    }
    let path = join(&url["path"], "/");
    if !path.is_empty() {
        text = format!("{text}/{path}");
    }
    text
}

fn map_url(url: &Value) -> (String, Vec<KeyValue>) {
    let text = url_text(url);
    match url["query"].as_array() {
        // The table is authoritative (it also holds the disabled rows); values are as typed in
        // the URL, so decode them or the sender would encode them twice.
        Some(_) => {
            let decode = |s: String| decode_component(&s).unwrap_or(s);
            let params = rows(&url["query"]).into_iter().map(|p| KeyValue { key: decode(p.key), value: decode(p.value), ..p }).collect();
            (text.split(['?', '#']).next().unwrap_or_default().to_string(), params)
        }
        None => split_url_query(&text),
    }
}

/// Postman sends these values as typed, so an encoded one is decoded here, or it would be encoded twice.
fn path_variables(url: &Value, text: &str) -> Vec<KeyValue> {
    let decode = |s: String| decode_component(&s.replace('+', "%2B")).unwrap_or(s);
    // v2.0 may name them by `id`.
    let named = |(row, source): (KeyValue, &Value)| KeyValue { key: if row.key.is_empty() { scalar_text(&source["id"]) } else { row.key }, value: decode(row.value), ..row };
    let given: Vec<KeyValue> = rows(&url["variable"]).into_iter().zip(url["variable"].as_array().into_iter().flatten()).map(named).collect();
    path_variable_rows(text, &given)
}

/// A description is a text, or an object with one.
pub(crate) fn description_text(description: &Value) -> String {
    description.as_str().or_else(|| description["content"].as_str()).unwrap_or_default().to_string()
}

/// The path belongs to the machine that exported it, and only the user may point a request at a
/// file outside the workspace: it is named in the summary instead of taken over.
fn note_file(src: &Value, owner: &str, skipped: &mut Vec<String>) {
    let name = src.as_str().or_else(|| src[0].as_str()).unwrap_or("(none)");
    skipped.push(format!("{owner}: choose the file to send again ({name})"));
}

fn map_part(part: &Value, owner: &str, skipped: &mut Vec<String>) -> MultipartPart {
    let is_file = part["type"] == "file";
    if is_file {
        note_file(&part["src"], owner, skipped);
    }
    MultipartPart {
        key: scalar_text(&part["key"]),
        kind: if is_file { PartKind::File } else { PartKind::Text },
        value: if is_file { String::new() } else { scalar_text(&part["value"]) },
        content_type: scalar_text(&part["contentType"]),
        enabled: part["disabled"] != true,
        description: scalar_text(&part["description"]),
    }
}

fn map_body(body: &Value, headers: &[KeyValue], owner: &str, skipped: &mut Vec<String>) -> RequestBody {
    if body["disabled"] == true {
        return RequestBody::None;
    }
    match body["mode"].as_str() {
        None => RequestBody::None,
        Some("urlencoded") => RequestBody::Form { fields: rows(&body["urlencoded"]) },
        Some("raw") => {
            let text = scalar_text(&body["raw"]);
            if text.is_empty() {
                return RequestBody::None;
            }
            let header = headers.iter().find(|h| h.enabled && h.key.eq_ignore_ascii_case("content-type"));
            let content_type = match header {
                Some(header) => header.value.clone(),
                None => match body["options"]["raw"]["language"].as_str() {
                    Some("json") => "application/json",
                    Some("xml") => "application/xml",
                    Some("html") => "text/html",
                    Some("javascript") => "application/javascript",
                    _ => "text/plain",
                }
                .to_string(),
            };
            RequestBody::Raw { content_type, text }
        }
        Some("graphql") => {
            let graphql = &body["graphql"];
            RequestBody::Graphql { query: scalar_text(&graphql["query"]), variables: scalar_text(&graphql["variables"]), operation_name: scalar_text(&graphql["operationName"]) }
        }
        Some("formdata") => RequestBody::Multipart { parts: body["formdata"].as_array().into_iter().flatten().map(|part| map_part(part, owner, skipped)).collect() },
        Some("file") => {
            note_file(&body["file"]["src"], owner, skipped);
            RequestBody::Binary { path: String::new(), content_type: String::new() }
        }
        Some(other) => {
            skipped.push(format!("{owner}: body type {other} is not supported yet"));
            RequestBody::None
        }
    }
}

pub fn map_request(request: &Value, owner: &str, skipped: &mut Vec<String>) -> RequestDoc {
    if request.is_string() {
        let (url, params) = map_url(request);
        return RequestDoc { url, params, ..RequestDoc::new_inheriting() }.with_path_variables_of_url();
    }
    let (url, params) = map_url(&request["url"]);
    let path_variables = path_variables(&request["url"], &url);
    let unfilled: Vec<String> = path_variables.iter().filter(|row| row.value.trim().is_empty()).map(|row| format!(":{}", row.key)).collect();
    if !unfilled.is_empty() {
        skipped.push(format!("{owner}: path variables {} have no value yet", unfilled.join(", ")));
    }
    let headers = rows(&request["header"]);
    RequestDoc {
        method: request["method"].as_str().unwrap_or("GET").to_ascii_uppercase(),
        body: map_body(&request["body"], &headers, owner, skipped),
        auth: map_auth(&request["auth"], owner, skipped),
        docs: description_text(&request["description"]),
        url,
        path_variables,
        params,
        headers,
        ..Default::default()
    }
}
