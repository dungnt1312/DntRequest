//! Finds signatures and hashes that hooks made in a text: in hexadecimal and Base64, also when that was encoded once
//! more. Of each only the first 8 bytes are known, which is enough to find it and useless to anybody else, so there is
//! room for very many. When some had to be forgotten (`hook_made_values`), everything that looks like one is hidden.

use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Digits and letters that hold 8 bytes.
const HEX_CHARS: usize = 16;
const BASE64_CHARS: usize = 11;
/// Those of the longest one there is, SHA-256.
const LONGEST_HEX: usize = 64;
const LONGEST_BASE64: usize = 43;
/// Those of the shortest one, MD5.
const SHORTEST_HEX: usize = 32;
const SHORTEST_BASE64: usize = 22;
/// How often capitals, small letters, digits and signs take turns in at least so many random characters; words and paths
/// do it less often. Rather a name too many is hidden than a signature shown.
const CHANGES: usize = 6;
/// Bytes one may take in a text, encoded twice.
pub(crate) const LONGEST_SPELLING: usize = 2 * LONGEST_HEX;

/// The keys are random already.
#[derive(Clone, Default)]
struct AsItIs(u64);

impl Hasher for AsItIs {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|byte| self.0 = self.0.rotate_left(8) ^ u64::from(*byte));
    }
    fn write_u64(&mut self, number: u64) {
        self.0 = number;
    }
}

#[derive(Clone, Default)]
pub(crate) struct Digests {
    known: Arc<HashSet<u64, BuildHasherDefault<AsItIs>>>,
    /// Some are not known any more.
    all: bool,
}

impl Digests {
    pub fn new(known: impl Iterator<Item = u64>, all: bool) -> Self {
        Self { known: Arc::new(known.collect()), all }
    }

    pub fn is_empty(&self) -> bool {
        self.known.is_empty() && !self.all
    }

    pub fn merge(&mut self, other: &Digests) {
        self.all |= other.all;
        if self.known.is_empty() {
            self.known = other.known.clone();
        } else if !Arc::ptr_eq(&self.known, &other.known) && !other.known.is_subset(&self.known) {
            Arc::make_mut(&mut self.known).extend(other.known.iter());
        }
    }

    /// Where they are in `text`.
    pub fn spots(&self, text: &str) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        if self.is_empty() {
            return found;
        }
        let bytes = text.as_bytes();
        self.scan(bytes, &mut |range| found.push(range));
        for run in runs(bytes, |byte| sextet(byte).is_some(), SHORTEST_BASE64) {
            for shift in 0..4 {
                let from = run.start + shift;
                self.scan(&decoded(&bytes[from..run.end]), &mut |inner| {
                    found.push(from + inner.start * 4 / 3..(from + (inner.end * 4).div_ceil(3)).min(run.end));
                });
            }
        }
        for run in runs(bytes, |byte| byte.is_ascii_hexdigit(), SHORTEST_HEX) {
            for from in [run.start, run.start + 1] {
                let pairs: Vec<u8> = bytes[from..run.end].chunks_exact(2).map(|pair| nibble(pair[0]) << 4 | nibble(pair[1])).collect();
                self.scan(&pairs, &mut |inner| found.push(from + inner.start * 2..from + inner.end * 2));
            }
        }
        found
    }

    fn scan(&self, bytes: &[u8], found: &mut impl FnMut(Range<usize>)) {
        for run in runs(bytes, |byte| byte.is_ascii_hexdigit(), HEX_CHARS) {
            if self.all && run.len() >= SHORTEST_HEX {
                found(run);
                continue;
            }
            let mut last = 0u64;
            for at in run.clone() {
                last = last << 4 | u64::from(nibble(bytes[at]));
                if at + 1 >= run.start + HEX_CHARS && self.known.contains(&last) {
                    let start = at + 1 - HEX_CHARS;
                    found(start..run.end.min(start + LONGEST_HEX));
                }
            }
        }
        for run in runs(bytes, |byte| sextet(byte).is_some(), BASE64_CHARS) {
            let padded = |end: usize| end + bytes[end..].iter().take(2).take_while(|byte| **byte == b'=').count();
            if self.all && run.len() >= SHORTEST_BASE64 && looks_random(&bytes[run.clone()]) {
                found(run.start..padded(run.end));
                continue;
            }
            let mut last = 0u128;
            for at in run.clone() {
                last = last << 6 | u128::from(sextet(bytes[at]).unwrap_or_default());
                // 11 characters are 66 bits.
                if at + 1 >= run.start + BASE64_CHARS && self.known.contains(&((last >> 2) as u64)) {
                    let start = at + 1 - BASE64_CHARS;
                    found(start..padded(run.end.min(start + LONGEST_BASE64)));
                }
            }
        }
    }
}

/// The first 8 bytes of one that is given in hexadecimal.
pub(crate) fn beginning_of(hex: &str) -> Option<u64> {
    u64::from_str_radix(hex.get(..HEX_CHARS)?, 16).ok()
}

/// The longest pieces of at least `shortest` bytes that all `belong`.
fn runs(bytes: &[u8], belongs: impl Fn(u8) -> bool, shortest: usize) -> Vec<Range<usize>> {
    let (mut found, mut start) = (Vec::new(), 0);
    for at in 0..=bytes.len() {
        if at == bytes.len() || !belongs(bytes[at]) {
            if at - start >= shortest {
                found.push(start..at);
            }
            start = at + 1;
        }
    }
    found
}

fn nibble(digit: u8) -> u8 {
    (digit as char).to_digit(16).unwrap_or_default() as u8
}

/// Of both alphabets.
fn sextet(byte: u8) -> Option<u8> {
    Some(match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'+' | b'-' => 62,
        b'/' | b'_' => 63,
        _ => return None,
    })
}

fn decoded(text: &[u8]) -> Vec<u8> {
    let whole = text.chunks(4).flat_map(|group| {
        let bits = group.iter().fold(0u32, |bits, byte| bits << 6 | u32::from(sextet(*byte).unwrap_or_default())) << (6 * (4 - group.len()));
        bits.to_be_bytes().into_iter().skip(1).take(group.len() * 6 / 8)
    });
    whole.collect()
}

fn looks_random(text: &[u8]) -> bool {
    let kind = |byte: &u8| match byte {
        b'A'..=b'Z' => 0,
        b'a'..=b'z' => 1,
        b'0'..=b'9' => 2,
        _ => 3,
    };
    text.iter().any(u8::is_ascii_uppercase) && text.iter().any(u8::is_ascii_lowercase) && text.windows(2).filter(|pair| kind(&pair[0]) != kind(&pair[1])).count() >= CHANGES
}

#[cfg(test)]
mod tests {
    use super::{Digests, beginning_of};
    use crate::secret_mask::SecretSet;
    use base64::Engine;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn masked(digests: &Digests, text: &str) -> String {
        let mut set = SecretSet::default();
        set.add_digests(digests);
        set.mask(text)
    }

    /// Every spelling a server may give it back in.
    fn spellings(bytes: &[u8]) -> Vec<String> {
        let hex = hex(bytes);
        let plain = [hex.clone(), hex.to_uppercase(), STANDARD.encode(bytes), URL_SAFE_NO_PAD.encode(bytes)];
        let nested = plain.iter().flat_map(|text| ["", "u", "us", "user:"].map(|user| STANDARD.encode(format!("{user}{text}"))));
        plain.iter().cloned().chain(nested).chain([plain[0].bytes().map(|byte| format!("{byte:02x}")).collect()]).collect()
    }

    #[test]
    fn a_known_one_is_found_in_every_spelling() {
        for n in 0..50 {
            let made = Sha256::digest(format!("made {n}"));
            for bytes in [&made[..], &made[..16], &made[..20]] {
                let digests = Digests::new(beginning_of(&hex(bytes)).into_iter(), false);
                for text in spellings(bytes) {
                    let shown = masked(&digests, &format!("a=1, \"{text}\" z"));
                    let (before, after) = shown.split_once("{{made by a hook}}").unwrap_or_else(|| panic!("{text} in {shown}"));
                    assert!(before.starts_with("a=1, \"") && before.len() <= 6 + 8 && after.ends_with("\" z") && after.len() <= 3 + 4, "{shown}");
                }
                // One it does not know stays.
                let other = hex(&Sha256::digest(b"other"));
                assert_eq!(masked(&digests, &other), other);
            }
        }
    }

    #[test]
    fn when_some_are_forgotten_all_that_look_like_one_are_hidden() {
        let digests = Digests::new(std::iter::empty(), true);
        for n in 0..300 {
            let made = Sha256::digest(format!("made {n}"));
            for text in spellings(&made).into_iter().chain(spellings(&made[..16])) {
                let shown = masked(&digests, &format!("sig={text};"));
                assert!(shown.contains("{{made by a hook}}") && !shown.contains(&text[4..text.len() - 4]), "{text}: {shown}");
            }
        }
        let words = "GET https://api.test/v1/customers/12345/open-orders-of-today 2026-12-30T10:11:12Z 550e8400-e29b-41d4-a716-446655440000 shop/auth/login";
        assert_eq!(masked(&digests, words), words);
    }

    /// Cut at the limit, the rest of it must not show.
    #[test]
    fn one_across_the_limit_is_masked_whole() {
        let hex = hex(&Sha256::digest(b"made"));
        let mut set = SecretSet::default();
        set.add_digests(&Digests::new(beginning_of(&hex).into_iter(), false));
        let (shown, cut) = set.mask_capped(&format!("{}{hex} and more", "x ".repeat(10)), 40);
        assert!(cut && !shown.contains(&hex[..4]), "{shown}");
    }
}
