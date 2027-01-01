//! The schema of a GraphQL API as a short outline: asked for through the gateway as the user, kept
//! beside the request as `<name>.graphql.json`, masked like everything in the workspace folder.

use crate::app_paths::write_file_atomic;
use crate::caller_policy::Caller;
use crate::item_path::ItemPath;
use crate::request_model::{RequestBody, RequestDoc};
use crate::response_example_masking::mask_json;
use crate::response_examples_store::collection_mask;
use crate::send_gateway::{SendContext, SendOutcome, send, send_saved};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

const SCHEMA_SUFFIX: &str = ".graphql.json";
const MAX_SCHEMA_BYTES: u64 = 20 * 1024 * 1024;
const INTROSPECTION: &str = "query IntrospectionQuery { __schema { queryType { name } mutationType { name } subscriptionType { name } types { kind name fields(includeDeprecated: true) { name args { name type { ...T } } type { ...T } } inputFields { name type { ...T } } enumValues { name } } } } fragment T on __Type { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name } } } } }";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaOutline {
    /// The types a query starts from come first.
    pub types: Vec<SchemaType>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaType {
    pub name: String,
    /// `query`, `mutation`, `subscription`, or GraphQL's own word (`object`, `enum`, …).
    pub kind: String,
    /// `user(id: ID!): User`, or the values of an enum.
    pub fields: Vec<String>,
}

/// `[User!]!`
fn type_name(json: &Value) -> String {
    match json["kind"].as_str() {
        Some("NON_NULL") => format!("{}!", type_name(&json["ofType"])),
        Some("LIST") => format!("[{}]", type_name(&json["ofType"])),
        _ => json["name"].as_str().unwrap_or("?").to_string(),
    }
}

fn typed(field: &Value) -> String {
    format!("{}: {}", field["name"].as_str().unwrap_or("?"), type_name(&field["type"]))
}

fn list<'a>(json: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    json[key].as_array().into_iter().flatten()
}

fn outline(answer: &Value) -> Result<SchemaOutline> {
    let schema = &answer["data"]["__schema"];
    if !schema.is_object() {
        let said = answer["errors"][0]["message"].as_str().unwrap_or("the answer holds no schema");
        bail!("the server did not give its schema: {}", said.chars().take(300).collect::<String>());
    }
    let mut types = Vec::new();
    for json in list(schema, "types") {
        let name = json["name"].as_str().unwrap_or_default();
        let kind = json["kind"].as_str().unwrap_or_default();
        if name.is_empty() || name.starts_with("__") || kind == "SCALAR" {
            continue;
        }
        let mut fields: Vec<String> = list(json, "fields")
            .map(|field| {
                let args: Vec<String> = list(field, "args").map(typed).collect();
                let args = if args.is_empty() { String::new() } else { format!("({})", args.join(", ")) };
                format!("{}{args}: {}", field["name"].as_str().unwrap_or("?"), type_name(&field["type"]))
            })
            .collect();
        fields.extend(list(json, "inputFields").map(typed));
        fields.extend(list(json, "enumValues").filter_map(|value| value["name"].as_str().map(String::from)));
        let root = [("queryType", "query"), ("mutationType", "mutation"), ("subscriptionType", "subscription")].into_iter().find(|(key, _)| schema[*key]["name"] == name);
        let rank = root.map_or(3, |(key, _)| ["queryType", "mutationType", "subscriptionType"].iter().position(|k| *k == key).unwrap_or(3));
        types.push((rank, SchemaType { name: name.to_string(), kind: root.map_or_else(|| kind.to_lowercase().replace('_', " "), |(_, word)| word.into()), fields }));
    }
    types.sort_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name)));
    Ok(SchemaOutline { types: types.into_iter().map(|(_, t)| t).collect() })
}

/// `<folder>/<name>.graphql.json`, given the item's path without a suffix.
fn schema_file_of(item: &Path) -> PathBuf {
    let mut file = item.as_os_str().to_os_string();
    file.push(SCHEMA_SUFFIX);
    file.into()
}

/// The outline follows its request. It can be fetched again, so a failure is not worth an error.
pub(crate) fn move_schema(from_item: &Path, to_item: &Path) {
    let from = schema_file_of(from_item);
    if from.is_file() {
        let _ = std::fs::rename(from, schema_file_of(to_item));
    }
}

pub(crate) fn delete_schema(item: &Path) {
    let _ = std::fs::remove_file(schema_file_of(item));
}

/// Asks the server of `doc` for its schema, with the auth and headers of the request, and keeps
/// the outline when the request is saved. For the user's button; agents have no way to this.
pub fn fetch_schema(ctx: &SendContext, path: Option<&ItemPath>, environment: Option<&str>, doc: &RequestDoc) -> Result<SchemaOutline> {
    let ask = RequestDoc { method: "POST".into(), body: RequestBody::Graphql { query: INTROSPECTION.into(), variables: String::new(), operation_name: "IntrospectionQuery".into() }, ..doc.clone() };
    let outcome = match path {
        Some(path) => send_saved(ctx, path, &ask, environment, Caller::User),
        None => send(ctx, &ask, None, None, Caller::User),
    };
    let response = match outcome {
        SendOutcome::Sent { response, .. } => response,
        SendOutcome::Blocked { reason, .. } | SendOutcome::Denied { reason, .. } => bail!(reason),
        SendOutcome::Failed { error, .. } => bail!(error),
    };
    ensure!(response.body_len() as u64 <= MAX_SCHEMA_BYTES, "the schema is larger than {} MB", MAX_SCHEMA_BYTES / (1024 * 1024));
    let body = response.full_body().context("couldn't read the answer")?;
    let answer: Value = serde_json::from_slice(&body).map_err(|_| anyhow!("status {}: the answer is not JSON", response.status))?;
    let mut json = serde_json::to_value(outline(&answer)?)?;
    let Some(path) = path else { return Ok(serde_json::from_value(json)?) };
    mask_json(&mut json, &collection_mask(&ctx.workspace, path, doc)?);
    if ctx.workspace.request_file(path)?.is_file() {
        write_file_atomic(&schema_file_of(&ctx.workspace.folder(path)?), serde_json::to_string_pretty(&json)?.as_bytes()).with_context(|| format!("couldn't keep the schema of {path}"))?;
    }
    Ok(serde_json::from_value(json)?)
}

/// The outline fetched last; `None` when there is none, or it is damaged.
pub fn read_schema(ws: &Workspace, path: &ItemPath) -> Option<SchemaOutline> {
    let text = std::fs::read_to_string(schema_file_of(&ws.folder(path).ok()?)).ok()?;
    serde_json::from_str(&text).ok()
}
