//! `list_response_examples` and `read_response_example`: the saved examples of a request, masked
//! by the store.

use crate::api_tool_registry::{FnTool, object_schema, path_arg, required_str, shown};
use crate::api_tool_send_result::capped;
use crate::response_examples_store::{ExampleEntry, list_example_entries, read_example};
use serde_json::{Value, json};

fn path_property() -> Value {
    json!({"type": "string", "description": "Saved request, `collection/folder/name` without extension"})
}

fn entry_json(entry: &ExampleEntry) -> Value {
    if entry.status == 0 {
        return json!({"label": entry.label, "damaged": true});
    }
    json!({"label": entry.label, "status": entry.status, "status_text": entry.status_text, "note": entry.note})
}

pub(crate) fn tools() -> [FnTool; 2] {
    [
        FnTool {
            name: "list_response_examples",
            description: "The response examples saved for a request: `label`, status and note of each; `damaged` is one whose file cannot be read.",
            parameters: || object_schema(json!({"path": path_property()}), &["path"]),
            label: |args| format!("List examples of {}", shown(args, "path")),
            run: |ctx, args| {
                let entries = list_example_entries(&ctx.workspace, &path_arg(args, "path")?)?;
                Ok(json!({"examples": entries.iter().map(entry_json).collect::<Vec<_>>()}))
            },
        },
        FnTool {
            name: "read_response_example",
            description: "One saved example of a request: the request and the response (status, headers, body of at most 20000 characters). Secret values appear as `{{name}}`.",
            parameters: || object_schema(json!({"path": path_property(), "label": {"type": "string", "description": "Name from list_response_examples"}}), &["path", "label"]),
            label: |args| format!("Read example {} of {}", shown(args, "label"), shown(args, "path")),
            run: |ctx, args| {
                let mut example = read_example(&ctx.workspace, &path_arg(args, "path")?, required_str(args, "label")?)?;
                if let Some(body) = &example.response.body {
                    let (text, cut) = capped(body);
                    example.response.truncated |= cut;
                    example.response.body = Some(text.to_string());
                }
                Ok(serde_json::to_value(example)?)
            },
        },
    ]
}
