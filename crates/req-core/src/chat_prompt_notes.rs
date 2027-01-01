//! What the chat's system prompt says about the open request and its environment. Names come from files somebody else
//! may have written: each one is a quoted string on one line, so that it cannot pass for a line of the prompt.

use crate::shown_text::one_line;
use serde_json::json;

const MAX_NAME_CHARS: usize = 80;
/// The model hands it back to the tools, so it is cut only where no real path ends.
const MAX_PATH_CHARS: usize = 400;

fn quoted(text: &str, max_chars: usize) -> String {
    json!(one_line(text, max_chars)).to_string()
}

/// `environment`: its name and the keys of its variables, never values.
pub fn environment_note(collection: &str, environment: Option<(&str, &[String])>) -> String {
    let collection = quoted(collection, MAX_NAME_CHARS);
    let Some((name, keys)) = environment else {
        return format!("No environment is selected for collection {collection}.\n");
    };
    let keys: Vec<String> = keys.iter().map(|key| quoted(key, MAX_NAME_CHARS)).collect();
    let keys = if keys.is_empty() { "(none)".to_string() } else { keys.join(", ") };
    format!("Environment selected for collection {collection}: {}. Its variables: {keys}.\n", quoted(name, MAX_NAME_CHARS))
}

pub fn open_request_note(path: &str) -> String {
    format!("The request open in the editor (\"this request\"): {}\n", quoted(path, MAX_PATH_CHARS))
}