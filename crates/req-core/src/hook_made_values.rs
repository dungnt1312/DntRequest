//! What hooks made, in the vault, for one purpose: to hide it for as long as a server may give it back, also after the
//! app was started again. Nothing here is ever sent, shown or exported. Of a signature only the beginning is kept
//! (`secret_mask_digests`); a value `vars.set` wants to write is kept whole while nothing else in the vault has it.

use crate::app_paths::now_ms;
use crate::command_secret_seen_values::{SeenValues, add_seen_values, count_seen, note_seen};
use crate::secret_mask::SecretSet;
use crate::secret_mask_digests::{Digests, beginning_of};
use crate::trusted_collection_store::TrustedCollection;
use anyhow::{Result, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// As for the values of commands.
const HIDDEN_FOR_DAYS: u64 = 90;
/// One a minute for more than two months.
const MAX_SIGNATURES: usize = 100_000;
const MAX_WAITING: usize = 1000;
const BYTES: usize = 8;

/// Holds secret values, so it deliberately has no `Debug`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct HookMadeValues {
    /// By the day they were last made, the first 8 bytes of each, oldest first, all in one Base64 text.
    signatures: BTreeMap<u64, String>,
    /// Some were dropped to make room. Until this day everything that looks like a signature is hidden instead.
    hide_all_until_day: u64,
    /// Values that wait for the user, by variable.
    waiting: SeenValues,
}

fn unpack(day: &str) -> Vec<u64> {
    let bytes = STANDARD_NO_PAD.decode(day).unwrap_or_default();
    bytes.chunks_exact(BYTES).map(|one| u64::from_be_bytes(one.try_into().unwrap_or_default())).collect()
}

fn pack(all: &[u64]) -> String {
    STANDARD_NO_PAD.encode(all.iter().flat_map(|one| one.to_be_bytes()).collect::<Vec<u8>>())
}

impl HookMadeValues {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn note_signatures(&mut self, made: &[u64], today: u64, limit: usize) {
        self.signatures.retain(|day, _| today.saturating_sub(*day) <= HIDDEN_FOR_DAYS);
        let mut now = self.signatures.get(&today).map(|day| unpack(day)).unwrap_or_default();
        let known: HashSet<u64> = now.iter().copied().collect();
        now.extend(made.iter().filter(|one| !known.contains(one)));
        if now.len() == known.len() {
            return;
        }
        self.signatures.insert(today, pack(&now));
        // 4 characters of Base64 are 3 bytes.
        let mut surplus = self.signatures.values().map(|day| day.len() * 3 / 4 / BYTES).sum::<usize>().saturating_sub(limit);
        while surplus > 0 {
            let Some(mut oldest) = self.signatures.first_entry() else { break };
            let (day, all) = (*oldest.key(), unpack(oldest.get()));
            let drops = surplus.min(all.len());
            self.hide_all_until_day = self.hide_all_until_day.max(day + HIDDEN_FOR_DAYS);
            if drops == all.len() {
                oldest.remove();
            } else {
                oldest.insert(pack(&all[drops..]));
            }
            surplus -= drops.max(1);
        }
    }

    pub fn add_to(&self, set: &mut SecretSet) {
        let today = now_ms() / DAY_MS;
        let counts = self.signatures.iter().filter(|(day, _)| today.saturating_sub(**day) <= HIDDEN_FOR_DAYS);
        set.add_digests(&Digests::new(counts.flat_map(|(_, day)| unpack(day)), today <= self.hide_all_until_day));
        add_seen_values(&self.waiting, set);
    }
}

impl TrustedCollection {
    /// Call before any of them can leave the app. `made`: in every spelling, of which the hexadecimal one counts.
    pub(crate) fn remember_signatures<'a>(&self, made: impl Iterator<Item = &'a String>) -> Result<()> {
        let is_hex = |text: &str| matches!(text.len(), 32 | 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        let mut beginnings: Vec<u64> = made.filter(|text| is_hex(text)).filter_map(|text| beginning_of(text)).collect();
        beginnings.sort_unstable();
        beginnings.dedup();
        if beginnings.is_empty() {
            return Ok(());
        }
        self.update(|data| data.hook_made_values.note_signatures(&beginnings, now_ms() / DAY_MS, MAX_SIGNATURES))
    }

    /// A value a hook wants to write and the user has not said yes to. One more than there is room for is refused: an
    /// older one that was dropped could be read by an agent.
    pub(crate) fn remember_waiting_value(&self, name: &str, value: &str) -> Result<()> {
        let mut fits = false;
        self.update(|data| {
            let waiting = &mut data.hook_made_values.waiting;
            fits = count_seen(waiting) < MAX_WAITING;
            if fits {
                note_seen(waiting.entry(name.to_string()).or_default(), value, now_ms());
            }
        })?;
        ensure!(fits, "too many values of hooks wait for the user, so \"{name}\" was not kept. Confirm the hook in Approvals");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{DAY_MS, HIDDEN_FOR_DAYS, HookMadeValues, beginning_of};
    use crate::app_paths::now_ms;
    use crate::secret_mask::SecretSet;

    fn one(n: u64) -> String {
        format!("{:016x}{:016x}", n.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1 << 63, n)
    }

    fn mask(values: &HookMadeValues, text: &str) -> String {
        let mut set = SecretSet::default();
        values.add_to(&mut set);
        set.mask(text)
    }

    #[test]
    fn what_is_dropped_becomes_unreadable_and_not_readable() {
        let today = now_ms() / DAY_MS;
        let mut values = HookMadeValues::default();
        (1..=10).for_each(|n| values.note_signatures(&[beginning_of(&one(n)).unwrap()], today - 20, 10));
        let stranger = one(99);
        assert_eq!(mask(&values, &format!("{} {stranger}", one(1))), format!("{{{{made by a hook}}}} {stranger}"));
        // Made again: nothing is dropped for it.
        let before = values.clone();
        values.note_signatures(&[beginning_of(&one(10)).unwrap()], today - 20, 10);
        assert!(before == values);
        values.note_signatures(&[beginning_of(&one(11)).unwrap()], today, 10);
        assert_eq!(values.signatures.len(), 2);
        assert_eq!(mask(&values, &format!("{} {stranger}", one(1))), "{{made by a hook}} {{made by a hook}}");
        assert_eq!(values.hide_all_until_day, today - 20 + HIDDEN_FOR_DAYS);
    }

    #[test]
    fn a_signature_goes_90_days_after_it_was_last_made() {
        let today = now_ms() / DAY_MS;
        let mut values = HookMadeValues::default();
        values.note_signatures(&[beginning_of(&one(1)).unwrap()], today - HIDDEN_FOR_DAYS - 1, 10);
        assert_eq!(mask(&values, &one(1)), one(1));
        values.note_signatures(&[beginning_of(&one(2)).unwrap()], today, 1);
        assert!(values.signatures.len() == 1 && values.hide_all_until_day == 0, "what is too old makes room without a word");
    }
}
