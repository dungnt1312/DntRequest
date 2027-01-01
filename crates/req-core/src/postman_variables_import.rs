//! Postman variables and shared auth on their way into a collection: plain values may live in
//! `collection.json` / `folder.json`, anything that may be a secret goes to the environment and so
//! to the vault. When in doubt it is a secret: an export often carries live tokens.

use crate::environment_store::EnvVar;
use crate::postman_collection_auth::scalar_text;
use crate::request_model::{AuthConfig, KeyValue};
use crate::variable_substitution::is_variable_name;
use serde_json::Value;
use std::collections::BTreeSet;

const SECRET_WORDS: [&str; 18] = ["tok", "pin", "otp", "secret", "password", "passwd", "pwd", "pass", "key", "auth", "credential", "session", "cookie", "jwt", "bearer", "private", "signature", "cert"];
/// A value this long that is one word is more likely a credential than text.
const LONG_WORD: usize = 20;

fn looks_secret(key: &str, value: &str, kind: &Value) -> bool {
    let key = key.to_lowercase();
    // An address may carry credentials: https://user:pass@host.
    let plain_url = value.contains("://") && !value.contains('@') && !value.contains('?');
    let one_word = value.chars().count() >= LONG_WORD && !value.contains(char::is_whitespace) && !value.starts_with("{{");
    *kind == "secret" || SECRET_WORDS.iter().any(|word| key.contains(word)) || (value.contains("://") && !plain_url) || (one_word && !plain_url)
}

/// One row per name (the last one wins, as in substitution), all secret.
pub(crate) fn variable_rows(list: &Value) -> Vec<(EnvVar, Value)> {
    let mut rows: Vec<(EnvVar, Value)> = Vec::new();
    for v in list.as_array().into_iter().flatten() {
        let Some(key) = v["key"].as_str().or_else(|| v["id"].as_str()).map(str::trim).filter(|k| !k.is_empty()) else { continue };
        let enabled = v["disabled"] != true && v["enabled"] != false;
        let row = (EnvVar { enabled, ..EnvVar::new(key, scalar_text(&v["value"])) }, v["type"].clone());
        match rows.iter_mut().find(|(known, _)| known.key == key) {
            Some(known) => *known = row,
            None => rows.push(row),
        }
    }
    rows
}

/// For the user: names that `{{name}}` cannot refer to.
pub(crate) fn unusable_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let unusable: BTreeSet<&str> = names.map(str::trim).filter(|name| !name.is_empty() && !is_variable_name(name)).collect();
    unusable.into_iter().map(|name| format!("The variable \"{}\" cannot be used by requests under this name: rename it with letters, digits, _ . - only", name.escape_debug())).collect()
}

/// The secrets of a whole import, for the collection's environment.
#[derive(Default)]
pub(crate) struct ImportedSecrets(pub Vec<EnvVar>, /** Names that stand for something else already. */ pub BTreeSet<String>);

impl ImportedSecrets {
    /// Keeps the secret rows and returns the plain ones.
    pub fn sort(&mut self, list: &Value) -> Vec<KeyValue> {
        let mut plain = Vec::new();
        for (row, kind) in variable_rows(list) {
            if !looks_secret(&row.key, &row.value, &kind) {
                plain.push(KeyValue { enabled: row.enabled, ..KeyValue::new(row.key, row.value) });
            } else if !self.0.iter().any(|known| known.key == row.key) {
                self.0.push(row);
            }
        }
        plain
    }

    /// Moves a literal into the vault: `value` becomes `{{name}}` (numbered when the name is taken
    /// by another value). Empty text and text that already holds a variable stay.
    pub fn add(&mut self, name: &str, value: &mut String) {
        if value.trim().is_empty() || value.contains("{{") {
            return;
        }
        // Made from a header or field name, which may hold more than a variable name can.
        let name: String = name.chars().take(48).map(|c| if is_variable_name(c.encode_utf8(&mut [0; 4])) { c } else { '_' }).collect();
        let taken = |name: &str| self.1.contains(name) || self.0.iter().any(|v| v.key == name && v.value != *value);
        let name = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}_{n}"))).find(|n| !taken(n)).unwrap_or_default();
        if !self.0.iter().any(|v| v.key == name) {
            self.0.push(EnvVar::new(name.clone(), value.clone()));
        }
        *value = format!("{{{{{name}}}}}");
    }

    /// Shared auth is written to a workspace file, so a literal credential becomes a variable.
    pub fn without_literals(&mut self, mut auth: AuthConfig) -> AuthConfig {
        match &mut auth {
            AuthConfig::Bearer { token } => self.add("auth_token", token),
            AuthConfig::Basic { password, .. } => self.add("auth_password", password),
            AuthConfig::ApiKey { value, .. } => self.add("auth_key", value),
            AuthConfig::None | AuthConfig::Inherit | AuthConfig::Oauth2 => {}
        }
        auth
    }
}
