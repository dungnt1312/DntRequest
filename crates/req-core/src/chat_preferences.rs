//! `%APPDATA%\ReqStudio\chat-preferences.json`: how the chat behaves. Separate from the window
//! prefs because the chat panel owns and changes it.

use crate::app_paths::app_data_dir;
use crate::settings_file_recovery::{load_settings, save_settings};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatPreferences {
    /// Writes of the AI wait for "Apply" (off unless the user turns it on).
    pub review_changes: bool,
}

impl Default for ChatPreferences {
    fn default() -> Self {
        Self { review_changes: false }
    }
}

fn file() -> std::path::PathBuf {
    app_data_dir().join("chat-preferences.json")
}

impl ChatPreferences {
    /// Changes wait for the user when nobody can say any more what was chosen.
    pub fn load() -> Self {
        load_settings(&file(), || Self { review_changes: true }).unwrap_or_default()
    }

    /// Best effort: a failed write only loses the choice after a restart. Settings reads it back.
    pub fn save(&self) {
        let _ = save_settings(&file(), self);
    }
}
