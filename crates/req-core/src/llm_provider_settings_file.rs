//! `%APPDATA%\ReqStudio\llm-settings.json`: the AI provider settings on disk. The API key is
//! never written as plain text: it is encrypted for the current Windows user (DPAPI, see
//! `windows_dpapi_secret`) and kept as base64 in `api_key_protected`. Files written by older
//! versions held a plain `api_key`: it is still read, and the file is rewritten at once so the
//! plain text leaves the disk. A key that cannot be decrypted (file copied from another machine /
//! Windows account) counts as "no key": the other settings stay and the owner enters it again.

use crate::llm_provider_settings::LlmSettings;
use crate::app_paths::app_data_dir as cache_dir;
use crate::error_log;
use crate::settings_file_recovery::{load_settings, save_settings};
use crate::windows_dpapi_secret::{protect, unprotect};
use anyhow::{Context, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The JSON shape. `Debug` is deliberately not derived (it would print the legacy plain key).
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct StoredSettings {
    base_url: String,
    model: String,
    /// Legacy plain-text key: read once for the migration, never written again.
    #[serde(skip_serializing)]
    api_key: String,
    /// base64 of the DPAPI blob of the key; empty = no key.
    api_key_protected: String,
}

fn settings_file() -> PathBuf {
    cache_dir().join("llm-settings.json")
}

/// Saved settings, those of the last good copy when the file is damaged, or empty ones.
pub fn load_llm_settings() -> LlmSettings {
    load_from(&settings_file())
}

pub fn save_llm_settings(settings: &LlmSettings) -> Result<()> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("couldn't create {}", dir.display()))?;
    save_to(&settings_file(), settings)
}

/// The key of a protected field; empty when it is missing, damaged or made for another user.
fn decrypt_key(protected: &str) -> String {
    if protected.is_empty() {
        return String::new();
    }
    let key = BASE64.decode(protected).ok().and_then(|blob| unprotect(&blob).ok()).and_then(|plain| String::from_utf8(plain).ok());
    key.unwrap_or_else(|| {
        error_log::note("llm-settings.json: couldn't decrypt the API key (file from another Windows computer / account?), enter the key again");
        String::new()
    })
}

fn load_from(path: &Path) -> LlmSettings {
    let stored = load_settings(path, StoredSettings::default).unwrap_or_default();
    let legacy_plain_key = !stored.api_key.trim().is_empty();
    let settings = LlmSettings {
        api_key: if legacy_plain_key { stored.api_key.trim().to_string() } else { decrypt_key(&stored.api_key_protected) },
        base_url: stored.base_url,
        model: stored.model,
    };
    if legacy_plain_key {
        // Migration: rewrite right away so the plain key is gone from the disk.
        if let Err(err) = save_to(path, &settings) {
            error_log::note_error("llm-settings.json: couldn't re-encrypt the API key yet", err.as_ref());
        }
    }
    settings
}

fn save_to(path: &Path, settings: &LlmSettings) -> Result<()> {
    let key = settings.api_key.trim();
    let api_key_protected = if key.is_empty() { String::new() } else { BASE64.encode(protect(key.as_bytes()).context("couldn't encrypt the API key")?) };
    let stored = StoredSettings {
        base_url: settings.base_url.trim().into(),
        model: settings.model.trim().into(),
        api_key: String::new(),
        api_key_protected,
    };
    // Temp file + rename and a second copy: a damaged file would drop the key too.
    save_settings(path, &stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMMY_KEY: &str = "sk-dummy-test-key-0123456789";

    /// A fresh temp folder per test (never the real data folder).
    fn scratch_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("req-llm-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("llm-settings.json")
    }

    fn cleanup(file: &Path) {
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    fn sample() -> LlmSettings {
        LlmSettings { base_url: "https://api.x.test/v1".into(), model: "m".into(), api_key: DUMMY_KEY.into() }
    }

    #[test]
    fn save_writes_only_the_protected_key_and_load_gives_it_back() {
        let file = scratch_file("roundtrip");
        save_to(&file, &LlmSettings { api_key: format!("  {DUMMY_KEY} "), ..sample() }).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(json.get("api_key").is_none(), "no plain key field");
        assert!(!json["api_key_protected"].as_str().unwrap().is_empty());
        #[cfg(windows)]
        assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains(DUMMY_KEY));
        assert_eq!(load_from(&file), sample());
        cleanup(&file);
    }

    #[test]
    fn a_legacy_plain_key_is_used_and_encrypted_on_the_first_load() {
        let file = scratch_file("migrate");
        let legacy = serde_json::json!({"base_url": "https://api.x.test/v1", "model": "m", "api_key": DUMMY_KEY});
        std::fs::write(&file, legacy.to_string()).unwrap();
        assert_eq!(load_from(&file), sample());
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(json.get("api_key").is_none(), "plain key removed from disk: {json}");
        assert!(!json["api_key_protected"].as_str().unwrap().is_empty());
        // Second load reads the protected form.
        assert_eq!(load_from(&file), sample());
        for entry in std::fs::read_dir(file.parent().unwrap()).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(!cfg!(windows) || !text.contains(DUMMY_KEY), "nor in the copy");
        }
        cleanup(&file);
    }

    #[test]
    fn a_damaged_file_does_not_lose_the_key() {
        let file = scratch_file("damaged");
        save_to(&file, &sample()).unwrap();
        std::fs::write(&file, [0u8; 64]).unwrap();
        assert_eq!(load_from(&file), sample());
        cleanup(&file);
    }

    #[test]
    fn an_undecryptable_key_is_empty_and_the_other_settings_stay() {
        let file = scratch_file("garbage");
        // Valid base64 of bytes that are no DPAPI blob, then text that is not base64 at all.
        for protected in [BASE64.encode(b"blob of another machine"), "%%% not base64 %%%".to_string()] {
            let stored = serde_json::json!({"base_url": "https://api.x.test/v1", "model": "m", "api_key_protected": protected});
            std::fs::write(&file, stored.to_string()).unwrap();
            let loaded = load_from(&file);
            // Off Windows the passthrough "decrypts" any valid base64, so only the shape is checked there.
            #[cfg(windows)]
            assert_eq!(loaded, LlmSettings { api_key: String::new(), ..sample() });
            assert_eq!(loaded.model, "m");
        }
        cleanup(&file);
    }

    #[test]
    fn missing_or_corrupt_files_give_empty_settings_and_no_key_stays_no_key() {
        let file = scratch_file("empty");
        assert_eq!(load_from(&file), LlmSettings::default());
        std::fs::write(&file, b"{ not json").unwrap();
        assert_eq!(load_from(&file), LlmSettings::default());
        save_to(&file, &LlmSettings { api_key: String::new(), ..sample() }).unwrap();
        assert_eq!(load_from(&file).api_key, "");
        cleanup(&file);
    }
}
