//! The values command secrets had, in the vault, for one purpose: to hide them after the app was started again. A server
//! may give back a value that is still valid when nothing in memory knows it any more. Nothing here is ever sent, shown
//! or exported; what a send needs comes from `command_secret_cache` or from a new run.

use crate::app_paths::now_ms;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How long after a value was last got it is still hidden.
const HIDDEN_FOR_MS: u64 = 90 * 24 * 60 * 60 * 1000;

/// Holds a secret value, so it deliberately has no `Debug`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SeenValue {
    value: String,
    /// When a run last gave it.
    at_ms: u64,
}

impl SeenValue {
    fn counts(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.at_ms) <= HIDDEN_FOR_MS
    }
}

/// By the name of the variable, oldest first. Part of the vault.
pub(crate) type SeenValues = BTreeMap<String, Vec<SeenValue>>;

/// Limited by age only: a count would let new values push out one that is still valid.
pub(crate) fn note_seen(values: &mut Vec<SeenValue>, value: &str, now_ms: u64) {
    values.retain(|seen| seen.value != value && seen.counts(now_ms));
    values.push(SeenValue { value: value.to_string(), at_ms: now_ms });
}

pub(crate) fn count_seen(seen: &SeenValues) -> usize {
    let now = now_ms();
    seen.values().flatten().filter(|seen| seen.counts(now)).count()
}

pub(crate) fn add_seen_values(seen: &SeenValues, set: &mut SecretSet) {
    let now = now_ms();
    set.add_all(seen.iter().flat_map(|(name, values)| values.iter().filter(|seen| seen.counts(now)).map(|seen| (name.as_str(), seen.value.as_str()))));
}

impl TrustedCollection {
    /// Call before anybody gets `value`. Without a command of that name there is nothing to keep it for: it was deleted
    /// meanwhile, or never saved.
    pub(crate) fn remember_command_value(&self, environment: &str, name: &str, value: &str) -> Result<()> {
        self.update(|data| {
            if !data.has_environment(environment) {
                return;
            }
            let trusted = data.environment_mut(environment);
            if trusted.commands.contains_key(name) {
                note_seen(trusted.command_values_to_hide.entry(name.to_string()).or_default(), value, now_ms());
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{HIDDEN_FOR_MS, SeenValues, add_seen_values, note_seen as note};
    use crate::app_paths::now_ms;
    use crate::secret_mask::SecretSet;

    #[test]
    fn a_value_goes_90_days_after_it_was_last_got() {
        let now = now_ms();
        let mut values = Vec::new();
        note(&mut values, "value-got-again", now - HIDDEN_FOR_MS - 2);
        note(&mut values, "value-of-long-ago", now - HIDDEN_FOR_MS - 1);
        note(&mut values, "value-got-again", now - 1000);
        assert!(values.iter().map(|seen| seen.value.as_str()).eq(["value-of-long-ago", "value-got-again"]));
        // Also when nothing new comes that would sweep it out.
        let mut set = SecretSet::default();
        add_seen_values(&SeenValues::from([("token".to_string(), values.clone())]), &mut set);
        assert_eq!(set.mask("value-of-long-ago value-got-again"), "value-of-long-ago {{token}}");
        note(&mut values, "value-of-today", now);
        assert!(values.iter().map(|seen| seen.value.as_str()).eq(["value-got-again", "value-of-today"]));
    }

    /// R5-2: as many as a server that always refuses can cause.
    #[test]
    fn a_flood_pushes_no_value_out() {
        let mut values = Vec::new();
        (0..3000).for_each(|n| note(&mut values, &format!("value-of-run-{n}"), now_ms()));
        assert!(values.len() == 3000 && values[0].value == "value-of-run-0");
    }
}
