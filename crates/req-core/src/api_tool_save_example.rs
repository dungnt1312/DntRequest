//! `save_response_example`: an agent proposes an example answer of a saved request, for example for its docs.

use crate::api_tool_example_source::{logged_response, renamed_from};
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, path_arg, required_str, shown};
use crate::app_paths::now_ms;
use crate::chat_change::{Change, apply_together, read_rel};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::response_examples_store::{EXAMPLES_SUFFIX, ExampleResponse, MAX_NOTE_CHARS, ResponseExample, example_file, list_examples, planned_example};
use crate::send_record::MAX_RECORD_BODY_BYTES;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub(crate) const SAVE_EXAMPLE: &str = "save_response_example";
const MAX_HEADERS: usize = 100;

fn headers(args: &Value) -> Result<Vec<(String, String)>> {
    if args["headers"].is_null() {
        return Ok(Vec::new());
    }
    let rows = args["headers"].as_array().context("\"headers\" must be a list of {\"key\", \"value\"}")?;
    ensure!(rows.len() <= MAX_HEADERS, "these are {} headers; at most {MAX_HEADERS} are possible", rows.len());
    let text = |row: &Value, key: &str| row[key].as_str().map(String::from).context("each of the \"headers\" needs a \"key\" and a \"value\"");
    rows.iter().map(|row| Ok((text(row, "key")?, text(row, "value")?))).collect()
}

fn written_response(args: &Value) -> Result<ExampleResponse> {
    let status = args["status"].as_u64().filter(|status| (100..=599).contains(status)).context("\"status\" must be a number from 100 to 599")?;

    let body = optional_str(args, "body")?.unwrap_or_default();
    ensure!(body.len() <= MAX_RECORD_BODY_BYTES, "the body has {} KB; at most {} KB are possible", body.len().div_ceil(1024), MAX_RECORD_BODY_BYTES >> 10);
    let status_text = optional_str(args, "status_text")?.unwrap_or_default().trim().to_string();
    Ok(ExampleResponse { status: status as u16, status_text, headers: headers(args)?, body: Some(body.to_string()), size_bytes: body.len(), ..Default::default() })
}

fn given_example(ctx: &ToolContext, args: &Value) -> Result<ResponseExample> {
    let response = logged_response(ctx, args)?.map_or_else(|| written_response(args), Ok)?;
    let note = optional_str(args, "note")?.unwrap_or_default().trim().to_string();
    Ok(ResponseExample { label: required_str(args, "label")?.to_string(), note, saved_at_ms: now_ms(), request: Default::default(), response })
}

/// The file under its new name, then the old one gone; everything in it but the note stays.
fn planned_rename(ctx: &ToolContext, definitions: &Workspace, path: &ItemPath, from: &str, args: &Value) -> Result<Vec<Change>> {
    let label = required_str(args, "label")?.trim();
    ensure!(!list_examples(definitions, path)?.iter().any(|known| same_name(known, label)), "{path} already has an example \"{label}\"");
    let old = example_file(definitions, path, from)?;
    let old_rel = format!("{path}{EXAMPLES_SUFFIX}/{}.json", old.label);
    let note = optional_str(args, "note")?.map_or_else(|| old.note.clone(), |note| note.trim().to_string());
    let (rel, example) = planned_example(definitions, path, ResponseExample { label: label.to_string(), note, ..old }, &workspace_secrets(&ctx.workspace)?)?;
    let written = Change::File { before: None, after: Some(serde_json::to_string_pretty(&example)?), rel };
    Ok(vec![written, Change::File { before: read_rel(definitions, &old_rel), after: None, rel: old_rel }])
}

/// What it would write, with the secrets of the real workspace hidden; the request is the one in `definitions` (the chat's
/// review copy, or the real workspace).
pub(crate) fn planned_example_changes(ctx: &ToolContext, definitions: &Workspace, args: &Value) -> Result<Vec<Change>> {
    let path = path_arg(args, "path")?;
    if let Some(from) = renamed_from(args)? {
        return planned_rename(ctx, definitions, &path, from, args);
    }
    let mut example = given_example(ctx, args)?;
    ensure!(definitions.request_file(&path)?.is_file(), "no saved request at {path}");
    example.request = definitions.read_request(&path)?;
    let (rel, example) = planned_example(definitions, &path, example, &workspace_secrets(&ctx.workspace)?)?;
    let folder = format!("{path}{EXAMPLES_SUFFIX}");
    let new = (!definitions.root().join(&folder).is_dir()).then_some(Change::Folder { rel: folder, implicit: true });
    let file = Change::File { before: read_rel(definitions, &rel), after: Some(serde_json::to_string_pretty(&example)?), rel };
    Ok(new.into_iter().chain([file]).collect())
}

pub(crate) fn example_saved(args: &Value) -> Value {
    json!({"saved": true, "path": args["path"], "label": args["label"], "note": "Saved with secrets hidden as {{name}}; read_response_example shows it."})
}

pub(crate) fn save_response_example(ctx: &ToolContext, args: &Value) -> Result<(Value, Vec<Change>)> {
    let mut changes = planned_example_changes(ctx, &ctx.workspace, args)?;
    apply_together(&mut changes, &ctx.workspace)?;
    Ok((example_saved(args), changes))
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: SAVE_EXAMPLE,
        description: "Save an example response of a saved request (status, headers, body and an optional note), kept beside the request for documentation; an example with the same name is replaced. Give the answer yourself (`status`, `headers`, `body`), or take a real one from the request log with `from_log`, or give an example another name with `rename_from`. Never invent an answer and present it as a real one: say in `note` where it comes from. Values of secrets are hidden as `{{name}}`.",
        parameters: || {
            let header = object_schema(json!({"key": {"type": "string"}, "value": {"type": "string"}}), &["key", "value"]);
            object_schema(
                json!({
                    "path": {"type": "string", "description": "Saved request, `collection/folder/name` without extension"},
                    "label": {"type": "string", "description": "Name of the example, for example `wrong password`; no `/`"},
                    "from_log": {"type": "integer", "description": "`id` of a row of query_request_log: its status, headers and body are kept, instead of `status`, `headers` and `body`"},
                    "rename_from": {"type": "string", "description": "Name of an example of this request that becomes `label`; its content stays, its note too unless `note` is given"},
                    "status": {"type": "integer", "description": "HTTP status, 100 to 599; needed without `from_log` and `rename_from`"},
                    "status_text": {"type": "string"},
                    "headers": {"type": "array", "items": header, "description": "At most 100"},
                    "body": {"type": "string", "description": "Text, at most 256 KB"},
                    "note": {"type": "string", "description": format!("What it shows and where it comes from, at most {MAX_NOTE_CHARS} characters")}
                }),
                &["path", "label"],
            )
        },
        label: |args| match args["rename_from"].as_str() {
            Some(from) => format!("Rename example {from} of {} to {}", shown(args, "path"), shown(args, "label")),
            None => format!("Save example {} of {}", shown(args, "label"), shown(args, "path")),
        },
        run: |ctx, args| Ok(save_response_example(ctx, args)?.0),
    }
}
