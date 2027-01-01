//! The saved responses of a Postman collection (`response` of an item) as response examples. They are written after
//! everything else, when the secrets of the import are in the vault and can be hidden.

use crate::app_paths::now_ms;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::item_path::ItemPath;
use crate::postman_collection_auth::scalar_text;
use crate::postman_collection_import::{free_name, safe_name};
use crate::postman_collection_request::map_request;
use crate::response_examples_store::{ExampleResponse, ResponseExample, list_examples, write_example};
use crate::secret_mask::SecretSet;
use crate::workspace_store::Workspace;
use anyhow::Result;
use serde_json::Value;

/// A list of rows, or one text with a header per line.
fn headers(list: &Value) -> Vec<(String, String)> {
    match list {
        Value::String(text) => text.lines().filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim().to_string(), value.trim().to_string())).collect(),
        list => list.as_array().into_iter().flatten().map(|row| (scalar_text(&row["key"]), scalar_text(&row["value"]))).filter(|(name, _)| !name.is_empty()).collect(),
    }
}

fn example_of(response: &Value, label: String) -> ResponseExample {
    let body = response["body"].as_str().map(String::from);
    // What the request cannot show was told about the request itself.
    let request = if response["originalRequest"].is_null() { Default::default() } else { map_request(&response["originalRequest"], "", &mut Vec::new()) };
    ResponseExample {
        label,
        note: String::new(),
        saved_at_ms: now_ms(),
        request,
        response: ExampleResponse {
            status: response["code"].as_u64().and_then(|code| u16::try_from(code).ok()).unwrap_or(200),
            status_text: scalar_text(&response["status"]),
            headers: headers(&response["header"]),
            size_bytes: body.as_ref().map_or(0, String::len),
            body: Some(body.unwrap_or_default()),
            ..Default::default()
        },
    }
}

fn write_one(ws: &Workspace, path: &ItemPath, response: &Value, mask: &SecretSet) -> Result<()> {
    let known = list_examples(ws, path)?;
    let label = free_name(&safe_name(&scalar_text(&response["name"]), "example"), |name| Ok(known.iter().any(|known| known.eq_ignore_ascii_case(name))))?;
    let mut example = example_of(response, label);
    if response["originalRequest"].is_null() {
        example.request = ws.read_request(path)?;
    }
    write_example(ws, path, example, mask).map(|_| ())
}

/// `found`: the requests that have some. One that cannot be written is told in `skipped`: the import is good without it.
pub(crate) fn write_examples(ws: &Workspace, found: &[(ItemPath, &Value)], skipped: &mut Vec<String>) {
    if found.is_empty() {
        return;
    }
    let Ok(mask) = workspace_secrets(ws) else {
        return skipped.push("the response examples were left out: the secrets of the workspace could not be read, so none could be hidden in them".into());
    };
    for (path, responses) in found {
        for response in responses.as_array().into_iter().flatten() {
            if let Err(error) = write_one(ws, path, response, &mask) {
                skipped.push(format!("{path}: a response example was left out: {error:#}"));
            }
        }
    }
}
