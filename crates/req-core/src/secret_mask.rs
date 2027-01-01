//! Replaces secret values (and their encoded forms) with `{{name}}` in anything an agent or a
//! log receives: as written, URL-encoded, hexadecimal, inside Base64 at any offset, and in every decoded
//! reading of the text (`secret_mask_views`). A value the server transforms in another way (a
//! hash, a slice, reversed) cannot be recognised.

use crate::environment_store::Environment;
use crate::hook_engine_report::DERIVED;
use crate::secret_mask_digests::{Digests, LONGEST_SPELLING};
use crate::secret_mask_forms::{base64_forms, base64_pieces, hex_forms, secret_forms};
use crate::secret_mask_views::views;
use aho_corasick::AhoCorasick;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

/// Shorter values are not masked: replacing them would mangle unrelated text.
pub const MIN_MASKED_SECRET: usize = 4;

/// A value at least this long is not found by trying candidates.
pub(crate) const GUESS_RESISTANT_CHARS: usize = 16;

/// A guess at a value shorter than this is never forgiven by time (`secret_guess_hits`).
pub(crate) const FORGIVABLE_CHARS: usize = 8;

/// One escaped byte takes up to this many (`\\u0041` inside a JSON string).
const MAX_ESCAPED_LEN: usize = 8;

/// Shorter texts are searched for one needle after the other, longer ones for all at once.
const LONG_TEXT: usize = 4096;

#[derive(Clone)]
pub(crate) struct Needle {
    pub text: String,
    pub name: String,
    /// The same for all spellings of one value.
    pub value: u64,
    /// A piece of Base64: its neighbours still hold some bits of the secret.
    pub piece: bool,
    pub guessable: bool,
    /// The value itself, not this spelling, has at least `FORGIVABLE_CHARS`.
    pub forgivable: bool,
    /// Made up by a server, not declared by the user.
    pub cookie: bool,
}

impl Needle {
    /// Not another spelling of the value.
    fn is_value(&self) -> bool {
        self.value == id_of(&self.text)
    }
}

fn id_of(value: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

fn is_base64_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"+/-_".contains(&byte)
}

/// Holds secret values, so it deliberately has no `Debug`.
#[derive(Clone, Default)]
pub struct SecretSet {
    /// Longest first.
    pub(crate) needles: Vec<Needle>,
    /// Finds all `needles` in one pass; made when a long text is searched. `None` inside: it could not be made.
    automaton: OnceLock<Option<Arc<AhoCorasick>>>,
    /// Hidden by `mask` and nothing more: finding one says nothing about a secret.
    digests: Digests,
}

fn floor_boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl SecretSet {
    /// All secret rows, disabled ones included (a server may still know their value).
    pub fn of(environment: &Environment) -> Self {
        let mut set = Self::default();
        for var in environment.variables.iter().filter(|v| v.secret && !v.key.trim().is_empty()) {
            set.add(var.key.trim(), &var.value);
        }
        set
    }

    pub fn add(&mut self, name: &str, value: &str) {
        self.add_values([(name, value)].into_iter(), false);
    }

    /// `add` for many values at once: the list is searched and sorted one time only.
    pub(crate) fn add_all<'a>(&mut self, values: impl Iterator<Item = (&'a str, &'a str)>) {
        self.add_values(values, false);
    }

    /// Masked like a secret; see `find_guess` for the one difference.
    pub(crate) fn add_cookie(&mut self, name: &str, value: &str) {
        self.add_values([(name, value)].into_iter(), true);
    }

    pub(crate) fn add_digests(&mut self, digests: &Digests) {
        self.digests.merge(digests);
    }

    fn add_values<'a>(&mut self, values: impl Iterator<Item = (&'a str, &'a str)>, cookie: bool) {
        let mut added: Vec<Needle> = Vec::new();
        for (name, value) in values.filter(|(_, value)| value.chars().count() >= MIN_MASKED_SECRET) {
            let (guessable, forgivable) = (value.chars().count() < GUESS_RESISTANT_CHARS, value.chars().count() >= FORGIVABLE_CHARS);
            let needle = |piece: bool| move |text: String| Needle { text, name: name.to_string(), value: id_of(value), piece, guessable, forgivable, cookie };
            added.extend(secret_forms(value).into_iter().map(needle(false)));
            added.extend(base64_pieces(value.as_bytes()).into_iter().map(needle(true)));
        }
        self.insert(added);
    }

    /// Masks the Base64 `user:password` pair of Basic auth when either side holds a secret.
    pub fn add_basic_pair(&mut self, username: &str, password: &str) {
        if let Some(name) = self.find(password).or_else(|| self.find(username)).map(String::from) {
            let (value, forgivable) = (id_of(&format!("{username}:{password}")), self.is_forgivable(&name));
            let needle = |text| Needle { text, name: name.clone(), value, piece: false, guessable: false, forgivable, cookie: false };
            self.insert(base64_forms(format!("{username}:{password}").as_bytes()).into_iter().map(needle).collect());
        }
    }

    /// The name of a value both know stays.
    pub(crate) fn merge(&mut self, other: SecretSet) {
        self.digests.merge(&other.digests);
        self.insert(other.needles);
    }

    /// Also masks the hexadecimal copies of every other spelling, as of a Basic pair: a hook makes them with one call.
    pub(crate) fn add_hex_copies(&mut self) {
        // What is hexadecimal itself has had its turn, so a second call adds nothing.
        let is_hex = |text: &str| text.bytes().all(|byte| byte.is_ascii_hexdigit());
        let whole = self.needles.iter().filter(|needle| !needle.piece && !is_hex(&needle.text));
        self.insert(whole.flat_map(|needle| hex_forms(needle.text.as_bytes()).map(|text| Needle { text, ..needle.clone() })).collect());
    }

    fn insert(&mut self, added: Vec<Needle>) {
        let mut places: HashMap<String, usize> = self.needles.iter().enumerate().map(|(at, needle)| (needle.text.clone(), at)).collect();
        for needle in added.into_iter().filter(|needle| needle.text.len() >= MIN_MASKED_SECRET) {
            match places.get(&needle.text) {
                // A cookie that holds a secret's value must not weaken the secret, and a value belongs to the secret that
                // is written like this, not to one with another spelling that looks the same (`AB12` in a host name).
                Some(&at) if !needle.cookie && (self.needles[at].cookie || needle.is_value() && !self.needles[at].is_value()) => self.needles[at] = needle,
                Some(_) => {}
                None => {
                    places.insert(needle.text.clone(), self.needles.len());
                    self.needles.push(needle);
                }
            }
        }
        self.needles.sort_by_key(|n| std::cmp::Reverse(n.text.len()));
        self.automaton = OnceLock::new();
    }

    /// The values that `before` does not know.
    pub(crate) fn unknown_to(&self, before: &SecretSet) -> SecretSet {
        let known: BTreeSet<u64> = before.needles.iter().map(|needle| needle.value).collect();
        SecretSet { needles: self.needles.iter().filter(|needle| !known.contains(&needle.value)).cloned().collect(), ..Default::default() }
    }

    /// Each value as it was added, with its name.
    pub(crate) fn values(&self) -> impl Iterator<Item = (&str, &str)> {
        self.needles.iter().filter(|needle| !needle.piece && needle.is_value()).map(|needle| (needle.name.as_str(), needle.text.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.needles.is_empty() && self.digests.is_empty()
    }

    /// Name of a secret that appears in `text` in any of its forms.
    pub fn find(&self, text: &str) -> Option<&str> {
        self.find_where(text, |_| true)
    }

    /// `find` for values short enough to be found by trying.
    pub(crate) fn find_guessable(&self, text: &str) -> Option<&str> {
        self.find_where(text, |n| n.guessable && !n.cookie)
    }

    /// `find` for the answer of a server, which knows the cookies it made itself. `sent`: the values (`Needle::value`) it
    /// may repeat.
    pub(crate) fn find_declared(&self, text: &str, sent: &BTreeSet<u64>) -> Option<&str> {
        self.find_where(text, |n| !n.cookie && !sent.contains(&n.value))
    }

    /// `find` in a text for secrets that could be part of a number.
    pub(crate) fn find_in_number(&self, text: &str) -> Option<&str> {
        self.find_where(text, |n| n.text.bytes().all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b)))
    }

    /// A secret that is this number written in another way (`000123456`, `1.23456e5`), whatever its sign.
    /// Numbers of fewer digits than a masked secret has say nothing.
    pub(crate) fn find_equal_number(&self, number: f64) -> Option<&str> {
        if number.to_string().bytes().filter(u8::is_ascii_digit).count() < MIN_MASKED_SECRET {
            return None;
        }
        let same = |n: &&Needle| !n.piece && n.text.trim().parse::<f64>().is_ok_and(|secret| secret.abs() == number.abs());
        self.needles.iter().find(same).map(|n| n.name.as_str())
    }

    fn find_where(&self, text: &str, counts: impl Fn(&Needle) -> bool) -> Option<&str> {
        let found = |text: &str| self.first_in(text, &counts).map(|n| n.name.as_str());
        found(text).or_else(|| views(text).iter().find_map(|view| found(&view.text)))
    }

    fn automaton_for(&self, text: &str) -> Option<&AhoCorasick> {
        if text.len() < LONG_TEXT || self.needles.is_empty() {
            return None;
        }
        self.automaton.get_or_init(|| AhoCorasick::new(self.needles.iter().map(|n| &n.text)).ok().map(Arc::new)).as_deref()
    }

    /// The first needle in the order of the list that `counts` and is in `text` as it stands.
    pub(crate) fn first_in(&self, text: &str, counts: impl Fn(&Needle) -> bool) -> Option<&Needle> {
        match self.automaton_for(text) {
            Some(all) => all.find_overlapping_iter(text).map(|found| found.pattern().as_usize()).filter(|at| counts(&self.needles[*at])).min().map(|at| &self.needles[at]),
            None => self.needles.iter().find(|n| counts(n) && text.contains(&n.text)),
        }
    }

    /// Only the values nobody finds by trying: safe to mask in text an agent wrote, where the
    /// mark on a guessable value would confirm the guess.
    pub fn guess_resistant(&self) -> SecretSet {
        SecretSet { needles: self.needles.iter().filter(|n| !n.guessable).cloned().collect(), automaton: OnceLock::new(), digests: self.digests.clone() }
    }

    /// Every occurrence in `text` of a needle that `counts`, as (start, end, needle).
    pub(crate) fn spots<'a>(&'a self, text: &str, counts: impl Fn(&Needle) -> bool) -> Vec<(usize, usize, &'a Needle)> {
        if let Some(all) = self.automaton_for(text) {
            let mut found: Vec<_> = all.find_overlapping_iter(text).map(|at| (at.pattern().as_usize(), at.start(), at.end())).filter(|(needle, ..)| counts(&self.needles[*needle])).collect();
            // As the loop below finds them.
            found.sort_unstable();
            return found.into_iter().map(|(needle, start, end)| (start, end, &self.needles[needle])).collect();
        }
        let mut found = Vec::new();
        for needle in self.needles.iter().filter(|needle| counts(needle)) {
            let mut from = 0;
            while let Some(at) = text[from..].find(&needle.text).map(|at| from + at) {
                found.push((at, at + needle.text.len(), needle));
                // Overlapping occurrences count too.
                from = at + text[at..].chars().next().map_or(1, char::len_utf8);
            }
        }
        found
    }

    /// `spots` with what has to be hidden of each.
    fn occurrences<'a>(&'a self, text: &str, digests: bool, out: &mut Vec<(usize, usize, &'a str)>) {
        if digests {
            out.extend(self.digests.spots(text).into_iter().map(|spot| (spot.start, spot.end, DERIVED)));
        }
        let bytes = text.as_bytes();
        out.extend(self.spots(text, |_| true).into_iter().map(|(mut start, mut end, needle)| {
            if needle.piece {
                start -= usize::from(start > 0 && is_base64_char(bytes[start - 1]));
                end += usize::from(bytes.get(end).is_some_and(|b| is_base64_char(*b)));
            }
            (start, end, needle.name.as_str())
        }));
    }

    /// Also those in a decoded reading of `text`, by where they start; they may overlap.
    fn found_in(&self, text: &str, digests: bool) -> Vec<(usize, usize, &str)> {
        let mut found = Vec::new();
        self.occurrences(text, digests, &mut found);
        for view in views(text) {
            let mut inside = Vec::new();
            self.occurrences(&view.text, digests, &mut inside);
            found.extend(inside.into_iter().map(|(start, end, name)| {
                let (start, end) = view.source_range(start, end);
                (start, end, name)
            }));
        }
        found.sort_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
        found
    }

    /// The names of all secrets in `text`.
    pub(crate) fn names_in(&self, text: &str) -> BTreeSet<String> {
        self.found_in(text, false).into_iter().map(|(_, _, name)| name.to_string()).collect()
    }

    /// The places `mask` would replace, by where they start; they may overlap.
    pub(crate) fn places(&self, text: &str) -> Vec<(usize, usize)> {
        self.found_in(text, true).into_iter().map(|(start, end, _)| (start, end)).collect()
    }

    pub fn mask(&self, text: &str) -> String {
        self.mask_capped(text, usize::MAX).0
    }

    /// Masks at most `limit` bytes of `text`; the flag says whether something was cut. A secret
    /// lying across the limit is masked whole, never left as a half.
    pub fn mask_capped(&self, text: &str, limit: usize) -> (String, bool) {
        let longest = self.needles.first().map_or(0, |n| n.text.len()).max(if self.digests.is_empty() { 0 } else { LONGEST_SPELLING });
        if longest == 0 {
            let stop = floor_boundary(text, limit);
            return (text[..stop].to_string(), stop < text.len());
        }
        let window = &text[..floor_boundary(text, limit.saturating_add(longest.saturating_mul(MAX_ESCAPED_LEN)))];
        let found = self.found_in(window, true);

        let mut out = String::new();
        let (mut done, mut covered) = (0, 0);
        for (start, end, name) in found {
            if start < covered {
                // Overlaps the previous match: swallow the tail as part of it.
                covered = covered.max(end);
                done = covered;
            } else if start < limit {
                out.push_str(&text[done..start]);
                out.push_str(&format!("{{{{{name}}}}}"));
                (done, covered) = (end, end);
            }
        }
        let stop = floor_boundary(text, limit).max(done);
        out.push_str(&text[done..stop]);
        let mut truncated = stop < text.len();
        if out.len() > limit {
            out.truncate(floor_boundary(&out, limit));
            truncated = true;
        }
        (out, truncated)
    }
}
