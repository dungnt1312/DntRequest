//! For the panel editor: a JSON response as indented lines with their paths, and what clicking
//! one of them means for the extract rule.

use crate::json_path_filter::key_path;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum LeafKind {
    Object,
    Array,
    Text,
    Number,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeLine {
    pub depth: usize,
    /// Key or index, then the value or its size.
    pub label: String,
    pub path: String,
    pub kind: LeafKind,
}

/// Items of an array shown before the rest is folded into one line: they are all alike.
const ARRAY_SHOWN: usize = 3;

fn preview(value: &Value) -> String {
    match value {
        Value::Object(map) => format!("{{{} keys}}", map.len()),
        Value::Array(list) => format!("[{} items]", list.len()),
        other => {
            let text = other.to_string();
            match text.char_indices().nth(60) {
                Some((end, _)) => format!("{}...", &text[..end]),
                None => text,
            }
        }
    }
}

fn kind(value: &Value) -> LeafKind {
    match value {
        Value::Object(_) => LeafKind::Object,
        Value::Array(_) => LeafKind::Array,
        Value::Number(_) => LeafKind::Number,
        Value::String(text) if text.trim().parse::<f64>().is_ok() => LeafKind::Number,
        Value::String(_) | Value::Bool(_) => LeafKind::Text,
        Value::Null => LeafKind::Other,
    }
}

fn walk(name: &str, path: String, value: &Value, depth: usize, limit: usize, out: &mut Vec<TreeLine>) {
    if out.len() >= limit || depth > 24 {
        return;
    }
    let label = if name.is_empty() { preview(value) } else { format!("{name}: {}", preview(value)) };
    out.push(TreeLine { depth, label, path: path.clone(), kind: kind(value) });
    match value {
        Value::Object(map) => map.iter().for_each(|(key, child)| walk(key, key_path(&path, key), child, depth + 1, limit, out)),
        Value::Array(list) => list.iter().take(ARRAY_SHOWN).enumerate().for_each(|(i, child)| walk(&i.to_string(), format!("{path}[{i}]"), child, depth + 1, limit, out)),
        _ => {}
    }
}

/// At most `limit` lines.
pub fn tree_lines(value: &Value, limit: usize) -> Vec<TreeLine> {
    let mut out = Vec::new();
    walk("", "$".to_string(), value, 0, limit, &mut out);
    out
}

/// Splits a clicked path at its last array index: `$.data[2].day` becomes the record list
/// `$.data[*]` and the path `$.day` inside a record. `None` when the path is in no array.
pub fn split_at_index(path: &str) -> Option<(String, String)> {
    let mut found = None;
    for (open, _) in path.match_indices('[') {
        let rest = &path[open + 1..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(']') {
            found = Some((open, open + digits + 2));
        }
    }
    let (open, end) = found?;
    Some((format!("{}[*]", &path[..open]), format!("${}", &path[end..])))
}
