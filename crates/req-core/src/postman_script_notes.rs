//! Scripts of a Postman collection as notes: kept as text in the item they belong to (`Hooks::imported`), so that the user can
//! read them and write a hook of their own. They are written for the objects of Postman and never run here.

use crate::hook_engine_types::HookLimits;
use crate::request_hooks::{ImportedScripts, is_no_script};
use serde_json::Value;

/// What an import tells about them.
#[derive(Default)]
pub(crate) struct ScriptNotes {
    count: usize,
}

/// `exec` is a list of lines or one text.
fn text_of(script: &Value) -> String {
    match &script["exec"] {
        Value::Array(lines) => lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        text => text.as_str().unwrap_or_default().to_string(),
    }
}

impl ScriptNotes {
    /// Those of `owner`: the collection, a folder or a request, which is now at `path`.
    pub fn take(&mut self, owner: &Value, path: &str, skipped: &mut Vec<String>) -> ImportedScripts {
        let mut found = ImportedScripts::default();
        for event in owner["event"].as_array().into_iter().flatten() {
            let slot = match event["listen"].as_str() {
                Some("prerequest") => &mut found.before,
                Some("test") => &mut found.after,
                _ => continue,
            };
            let mut text = text_of(&event["script"]);
            if is_no_script(&text) {
                continue;
            }
            self.count += 1;
            // Each of its own, and also all of one place together.
            let room = HookLimits::DEFAULT.script_bytes.saturating_sub(if slot.is_empty() { 0 } else { slot.len() + 2 });
            if text.len() > room {
                text.truncate(text.floor_char_boundary(room));
                skipped.push(format!("{path}: a script is longer than {} KB and was cut", HookLimits::DEFAULT.script_bytes >> 10));
            }
            if !slot.is_empty() && !text.is_empty() {
                slot.push_str("\n\n");
            }
            slot.push_str(&text);
        }
        found
    }

    /// For the summary; `None` = the file had none.
    pub fn line(&self) -> Option<String> {
        let (count, were) = (self.count, if self.count == 1 { "script was kept as a note" } else { "scripts were kept as notes" });
        (count > 0).then(|| format!("{count} {were} in the Hooks section of the collection, folder or request. They do not run. Imported scripts may contain passwords or keys."))
    }
}
