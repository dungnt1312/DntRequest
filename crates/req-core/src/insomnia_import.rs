//! An Insomnia v4 export: one flat list of resources tied together by `parentId`.

use crate::environment_store::EnvVar;
use crate::folder_settings::FolderSettings;
use crate::imported_collection::{ImportedCollection, ImportedItem};
use crate::postman_collection_auth::scalar_text;
use crate::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use crate::url_query_codec::split_url_query;
use anyhow::{Context, Result};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// Deeper nesting (or a loop of parents) is cut off.
const MAX_DEPTH: usize = 30;

/// `{{ _.name }}` and `{{ name }}`.
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*(?:_\.)?([\w.\-\[\]']+)\s*\}\}").expect("valid pattern"));

pub(crate) fn is_insomnia(json: &Value) -> bool {
    json["_type"] == "export" && json["resources"].is_array()
}

struct Reader<'a> {
    resources: &'a [Value],
    skipped: Vec<String>,
    seen: BTreeSet<&'a str>,
}

/// Insomnia's variables as ours; `{% tags %}` are code and stay as text.
fn text(value: &Value) -> String {
    VARIABLE.replace_all(&scalar_text(value), "{{$1}}").into_owned()
}

fn rows(list: &Value, name: &str) -> Vec<KeyValue> {
    let row = |row: &Value| KeyValue { key: text(&row[name]), value: text(&row["value"]), enabled: row["disabled"] != true, description: scalar_text(&row["description"]) };
    list.as_array().into_iter().flatten().map(row).filter(|r| !r.key.is_empty()).collect()
}

/// Nested objects become `a.b` names, as Insomnia addresses them.
fn variables(data: &Value, prefix: &str, out: &mut Vec<EnvVar>) {
    for (name, value) in data.as_object().into_iter().flatten() {
        let name = format!("{prefix}{name}");
        match value {
            Value::Object(_) => variables(value, &format!("{name}."), out),
            other => out.push(EnvVar::new(name, text(other))),
        }
    }
}

impl<'a> Reader<'a> {
    fn children(&self, parent: &str) -> Vec<&'a Value> {
        let mut found: Vec<&Value> = self.resources.iter().filter(|r| r["parentId"].as_str() == Some(parent)).collect();
        found.sort_by(|a, b| a["metaSortKey"].as_f64().unwrap_or(0.).total_cmp(&b["metaSortKey"].as_f64().unwrap_or(0.)));
        found
    }

    fn auth(&mut self, auth: &Value, owner: &str) -> AuthConfig {
        if auth["disabled"] == true {
            return AuthConfig::None;
        }
        match auth["type"].as_str() {
            None => AuthConfig::Inherit,
            Some("none") => AuthConfig::None,
            Some("bearer") => AuthConfig::Bearer { token: text(&auth["token"]) },
            Some("basic") => AuthConfig::Basic { username: text(&auth["username"]), password: text(&auth["password"]) },
            Some("apikey") if auth["addTo"] != "cookie" => AuthConfig::ApiKey { key: text(&auth["key"]), value: text(&auth["value"]), in_query: auth["addTo"] == "queryParams" },
            Some("oauth2") => {
                self.skipped.push(format!("{owner}: oauth2 is kept as the kind of auth; set up the sign-in in the Auth section"));
                AuthConfig::Oauth2
            }
            Some(other) => {
                self.skipped.push(format!("{owner}: auth type {other} is not supported"));
                AuthConfig::None
            }
        }
    }

    fn body(&mut self, body: &Value, owner: &str) -> RequestBody {
        let kind = body["mimeType"].as_str().unwrap_or_default();
        match kind {
            "" if body["text"].as_str().unwrap_or_default().is_empty() => RequestBody::None,
            "application/x-www-form-urlencoded" => RequestBody::Form { fields: rows(&body["params"], "name") },
            "multipart/form-data" => {
                let part = |part: &Value| {
                    let is_file = part["type"] == "file";
                    let made = if is_file { MultipartPart::file(text(&part["name"]), "") } else { MultipartPart::text(text(&part["name"]), text(&part["value"])) };
                    (MultipartPart { enabled: part["disabled"] != true, ..made }, is_file)
                };
                let parts: Vec<_> = body["params"].as_array().into_iter().flatten().map(part).collect();
                if parts.iter().any(|(_, is_file)| *is_file) {
                    self.skipped.push(format!("{owner}: choose the files of the body again"));
                }
                RequestBody::Multipart { parts: parts.into_iter().map(|(part, _)| part).collect() }
            }
            "application/octet-stream" if body["fileName"].is_string() => {
                self.skipped.push(format!("{owner}: choose the file of the body again"));
                RequestBody::Binary { path: String::new(), content_type: kind.into() }
            }
            "application/graphql" => {
                // The text is the JSON that is sent.
                let sent: Value = serde_json::from_str(body["text"].as_str().unwrap_or_default()).unwrap_or_default();
                let variables = if sent["variables"].is_object() { serde_json::to_string_pretty(&sent["variables"]).unwrap_or_default() } else { String::new() };
                RequestBody::Graphql { query: text(&sent["query"]), variables: text(&Value::from(variables)), operation_name: text(&sent["operationName"]) }
            }
            kind => RequestBody::Raw { content_type: if kind.is_empty() { "text/plain".into() } else { kind.into() }, text: text(&body["text"]) },
        }
    }

    fn request(&mut self, resource: &Value, name: &str) -> RequestDoc {
        let (url, mut params) = split_url_query(&text(&resource["url"]));
        params.extend(rows(&resource["parameters"], "name"));
        for script in ["preRequestScript", "afterResponseScript"] {
            if !resource[script].as_str().unwrap_or_default().trim().is_empty() {
                self.skipped.push(format!("{name}: its script was left out"));
            }
        }
        if resource.to_string().contains("{%") {
            self.skipped.push(format!("{name}: uses template tags ({{% … %}}), which are kept as text"));
        }
        RequestDoc {
            method: resource["method"].as_str().unwrap_or("GET").to_ascii_uppercase(),
            url,
            params,
            headers: rows(&resource["headers"], "name"),
            body: self.body(&resource["body"], name),
            auth: self.auth(&resource["authentication"], name),
            docs: scalar_text(&resource["description"]),
            ..Default::default()
        }
    }

    fn items(&mut self, parent: &str, depth: usize) -> Vec<ImportedItem> {
        let mut out = Vec::new();
        for resource in self.children(parent) {
            let (Some(id), name) = (resource["_id"].as_str(), scalar_text(&resource["name"])) else { continue };
            if depth > MAX_DEPTH || !self.seen.insert(id) {
                continue;
            }
            match resource["_type"].as_str().unwrap_or_default() {
                "request_group" => {
                    let mut own = Vec::new();
                    variables(&resource["environment"], "", &mut own);
                    let settings = FolderSettings {
                        auth: self.auth(&resource["authentication"], &name),
                        headers: rows(&resource["headers"], "name"),
                        variables: own.into_iter().map(|v| KeyValue::new(v.key, v.value)).collect(),
                        ..Default::default()
                    };
                    let items = self.items(id, depth + 1);
                    out.push(ImportedItem::Folder { name, settings, items });
                }
                "request" => {
                    let doc = Box::new(self.request(resource, &name));
                    out.push(ImportedItem::Request { name, doc });
                }
                "grpc_request" | "websocket_request" | "unit_test_suite" | "socketio_request" => {
                    self.skipped.push(format!("{name}: {} is not supported", resource["_type"].as_str().unwrap_or_default().replace('_', " ")));
                }
                _ => {}
            }
        }
        out
    }

    /// The base environment, then one per sub-environment with the base's values below its own.
    fn environments(&self, workspace: &str) -> Vec<(String, Vec<EnvVar>)> {
        let mut out = Vec::new();
        for base in self.children(workspace).into_iter().filter(|r| r["_type"] == "environment") {
            let mut shared = Vec::new();
            variables(&base["data"], "", &mut shared);
            let children = base["_id"].as_str().map(|id| self.children(id)).unwrap_or_default();
            if !shared.is_empty() || children.is_empty() {
                out.push((scalar_text(&base["name"]), shared.clone()));
            }
            for child in children {
                let mut own = Vec::new();
                variables(&child["data"], "", &mut own);
                own.extend(shared.iter().filter(|v| !own.iter().any(|o| o.key == v.key)).cloned().collect::<Vec<_>>());
                out.push((scalar_text(&child["name"]), own));
            }
        }
        out.retain(|(_, variables)| !variables.is_empty());
        out
    }
}

/// The first workspace of the file.
pub(crate) fn read_insomnia(json: &Value) -> Result<ImportedCollection> {
    let resources = json["resources"].as_array().context("the export has no resources")?;
    let mut workspaces = resources.iter().filter(|r| r["_type"] == "workspace");
    let workspace = workspaces.next().context("the export has no workspace")?;
    let id = workspace["_id"].as_str().context("the workspace has no id")?;
    let mut reader = Reader { resources, skipped: Vec::new(), seen: BTreeSet::new() };
    let items = reader.items(id, 0);
    for other in workspaces {
        reader.skipped.push(format!("Workspace {} was left out: one is imported at a time", scalar_text(&other["name"])));
    }
    Ok(ImportedCollection { name: scalar_text(&workspace["name"]), items, environments: reader.environments(id), skipped: reader.skipped, ..Default::default() })
}
