//! The response filter box: a text starting with `$` is a JSONPath, anything else keeps the lines
//! containing it. The response itself is never changed. Run it off the UI thread.

use crate::json_path_filter::parse;
use crate::json_tree_rows::JsonTree;
use serde_json::Value;

/// Matches written into the result text and tree; the count is always the full one.
pub const MAX_SHOWN_MATCHES: usize = 1_000;
const MAX_RESULT_BYTES: usize = 2 * 1024 * 1024;

pub struct Filtered {
    pub matches: usize,
    /// What the Pretty view shows.
    pub text: String,
    /// A JSONPath's matches as their own tree; a text filter keeps the full tree (see
    /// `JsonTree::matching`).
    pub tree: Option<JsonTree>,
}

/// `Ok(None)` when the query is blank. The error is a sentence for the screen.
pub fn filter_response(query: &str, pretty: &str, json: Option<&Value>) -> Result<Option<Filtered>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(None);
    }
    if !query.starts_with('$') {
        let needle = query.to_lowercase();
        let mut text = String::new();
        let mut matches = 0;
        for line in pretty.lines().filter(|line| line.to_lowercase().contains(&needle)) {
            matches += 1;
            if text.len() < MAX_RESULT_BYTES {
                text.push_str(line);
                text.push('\n');
            }
        }
        return Ok(Some(Filtered { matches, text, tree: None }));
    }
    let json = json.ok_or("JSONPath works on JSON bodies only; type plain text to filter lines.")?;
    let path = parse(query).map_err(|e| format!("{e:#}"))?;
    let found = path.select_with_paths(json);
    let matches = found.len();
    let shown = &found[..matches.min(MAX_SHOWN_MATCHES)];
    let write = |value: &Value| serde_json::to_string_pretty(value).unwrap_or_default();
    let text = match shown {
        [] => String::new(),
        [(_, one)] => write(one),
        many => {
            let mut out = String::from("[\n");
            for (index, (_, value)) in many.iter().enumerate() {
                if out.len() >= MAX_RESULT_BYTES {
                    break;
                }
                if index > 0 {
                    out.push_str(",\n");
                }
                out.push_str("  ");
                out.push_str(&write(value).replace('\n', "\n  "));
            }
            out.push_str("\n]");
            out
        }
    };
    let tree = JsonTree::build(shown.iter().map(|(path, value)| (path.clone(), *value)));
    Ok(Some(Filtered { matches, text, tree: Some(tree) }))
}
