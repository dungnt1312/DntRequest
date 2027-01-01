//! How keys are written for people: "ctrl-shift-p" is shown as "Ctrl+Shift+P".

use super::{CommandId, command};

/// One label per key of the chord.
pub fn key_parts(keys: &str) -> Vec<String> {
    keys.split('-')
        .map(|part| match part {
            "ctrl" => "Ctrl".into(),
            "shift" => "Shift".into(),
            "alt" => "Alt".into(),
            "enter" => "Enter".into(),
            "escape" => "Esc".into(),
            "delete" => "Del".into(),
            "tab" => "Tab".into(),
            "pageup" => "PageUp".into(),
            "pagedown" => "PageDown".into(),
            "up" => "Up".into(),
            "down" => "Down".into(),
            other => other.to_uppercase(),
        })
        .collect()
}

pub fn key_label(keys: &str) -> String {
    key_parts(keys).join("+")
}

/// The command's main shortcut, if it has one.
pub fn shortcut(id: CommandId) -> Option<String> {
    command(id).default_keys.first().map(|keys| key_label(keys))
}

/// Tooltip text: "Send request (Ctrl+Enter)".
pub fn with_shortcut(text: &str, id: CommandId) -> String {
    match shortcut(id) {
        Some(keys) => format!("{text} ({keys})"),
        None => text.to_string(),
    }
}
