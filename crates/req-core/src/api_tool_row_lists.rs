//! The lists of rows an agent writes (params, headers, form fields, parts, variables). A list replaces the old one, but a row
//! that says nothing about its `description` keeps the one of the row it stands for: agents left it out, and what the user
//! had written there was lost.

use anyhow::{Result, bail};
use serde_json::Value;

const ROW: [&str; 4] = ["key", "value", "enabled", "description"];
const PART: [&str; 6] = ["key", "type", "value", "content_type", "enabled", "description"];

fn key_of(row: &Value) -> String {
    row["key"].as_str().unwrap_or_default().trim().to_string()
}

/// The description of the row in `known` with the key of `rows[at]`; the second row of one key goes with the second one there.
fn known_description<'a>(rows: &[Value], at: usize, known: &'a [Value], same: fn(&str, &str) -> bool) -> Option<&'a Value> {
    let key = key_of(&rows[at]);
    let earlier = rows[..at].iter().filter(|row| same(&key_of(row), &key)).count();
    known.iter().filter(|row| same(&key_of(row), &key)).nth(earlier)?.get("description")
}

/// `rows` as they are written over `known`. `name`: what the list is called in the arguments. Anything that is no list of
/// objects is left to the code that reads the whole.
fn with_known_descriptions(name: &str, rows: &Value, known: &Value, fields: &[&str]) -> Result<Value> {
    let Some(rows) = rows.as_array() else { return Ok(rows.clone()) };
    let same: fn(&str, &str) -> bool = if name == "headers" { |a, b| a.eq_ignore_ascii_case(b) } else { |a, b| a == b };
    let known = known.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut out = rows.clone();
    for (at, row) in out.iter_mut().enumerate() {
        let Some(map) = row.as_object_mut() else { continue };
        if let Some(unknown) = map.keys().find(|key| !fields.contains(&key.as_str())) {
            bail!("{name}[{at}] has the unknown field \"{unknown}\"; a row has {}", fields.join(", "));
        }
        if !map.contains_key("description") && let Some(description) = known_description(rows, at, known, same) {
            map.insert("description".into(), description.clone());
        }
    }
    Ok(Value::Array(out))
}

/// One list of rows.
pub(crate) fn written_rows(name: &str, rows: &Value, known: &Value) -> Result<Value> {
    with_known_descriptions(name, rows, known, &ROW)
}

/// A body with the rows of its fields or parts.
pub(crate) fn written_body(body: &Value, known: &Value) -> Result<Value> {
    let mut body = body.clone();
    for (key, name, fields) in [("fields", "body.fields", &ROW[..]), ("parts", "body.parts", &PART[..])] {
        if let Some(rows) = body.get(key) {
            body[key] = with_known_descriptions(name, rows, &known[key], fields)?;
        }
    }
    Ok(body)
}

/// `settings` are replaced as a whole; one that agents did not know of stays when they leave it out.
pub(crate) fn written_settings(settings: &Value, known: &Value) -> Value {
    let mut settings = settings.clone();
    if let (Some(map), Some(stream)) = (settings.as_object_mut(), known.get("stream")) {
        map.entry("stream").or_insert_with(|| stream.clone());
    }
    settings
}
