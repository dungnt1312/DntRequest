//! What a text of an agent holds of the secrets: as written, behind several layers of escapes, or put together from
//! the values of variables.

use crate::hook_engine_report::DERIVED;
use crate::secret_mask::{GUESS_RESISTANT_CHARS, Needle, SecretSet};
use crate::secret_mask_views::{View, nested_views};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Whether the URL parser keeps `c`; the others it drops wherever they stand.
pub(crate) fn stays_in_url(c: char) -> bool {
    !matches!(c, '\t' | '\r' | '\n')
}

fn as_in_url(text: &str) -> String {
    text.chars().filter(|c| stays_in_url(*c)).collect()
}

/// A short cookie does not count: servers set values such as `dark` or the name of a shop, and an agent writing that
/// word is not guessing.
fn is_written(needle: &Needle) -> bool {
    !(needle.cookie && needle.guessable)
}

/// Short enough to be found by trying.
fn is_short(needle: &Needle) -> bool {
    needle.guessable && !needle.cookie
}

/// Everything but cookies and what hooks made: nobody guesses a signature.
fn is_secret(needle: &Needle) -> bool {
    !needle.cookie && needle.name != DERIVED
}

/// How often each secret is in a text, by `Needle::value`, and its name.
pub(crate) type Held<'a> = BTreeMap<u64, (usize, &'a str)>;

impl SecretSet {
    fn agent_views(&self, text: &str) -> Vec<View> {
        // `+` is a space in a query; of no interest when no secret has one.
        nested_views(text, self.needles.iter().any(|needle| needle.text.contains(' ')))
    }

    /// `find` for text an agent wrote.
    pub(crate) fn find_guess(&self, text: &str) -> Option<&str> {
        self.find_written(text, is_written)
    }

    fn find_written(&self, text: &str, counts: impl Fn(&Needle) -> bool) -> Option<&str> {
        let found = |text: &str| self.first_in(text, &counts).map(|n| n.name.as_str());
        found(text).or_else(|| self.agent_views(text).iter().find_map(|view| found(&view.text)))
    }

    /// Whether time may forgive a hit on the secret `name`: every value of that name is long enough. `false` also when none
    /// is known here.
    pub(crate) fn is_forgivable(&self, name: &str) -> bool {
        let mut known = self.needles.iter().filter(|needle| needle.name == name).peekable();
        known.peek().is_some() && known.all(|needle| needle.forgivable)
    }

    /// `find_guess` for a value that is stored as a secret itself, which may be one already (the same token in two
    /// environments). `Err` = it holds a secret in another way; `Ok(Some)` = it is the one of that name, and whether it
    /// could be found by trying.
    pub(crate) fn find_stored(&self, value: &str) -> Result<Option<(String, bool)>, String> {
        let Some(whole) = self.needles.iter().find(|n| is_written(n) && !n.piece && n.text == value) else {
            // In a URL it would be sent without its line breaks, by a name that hides what it makes.
            return self.find_guess(value).or_else(|| self.find_guess(&as_in_url(value))).map_or(Ok(None), |name| Err(name.to_string()));
        };
        // A secret can hold a spelling of itself: `https://a.test/` is also searched for without its last `/`.
        let mut own = Self::default();
        own.add("", value);
        if let Some(name) = self.find_written(value, |n| is_written(n) && !own.needles.iter().any(|mine| mine.text == n.text)) {
            return Err(name.to_string());
        }
        let guessable = self.find_guessable(value);
        let short = guessable.is_some() || value.chars().count() < GUESS_RESISTANT_CHARS;
        Ok(Some((guessable.unwrap_or(&whole.name).to_string(), short)))
    }

    /// A short secret in a text that is made of `parts`: one inside a single part was there before, one that reaches over
    /// the edge was put together.
    pub(crate) fn find_assembled(&self, text: &str, parts: &[Range<usize>]) -> Option<&str> {
        self.find_outside(text, parts, is_short)
    }

    /// `find_guess`, but for what is inside one of `parts`.
    pub(crate) fn find_guess_outside(&self, text: &str, parts: &[Range<usize>]) -> Option<&str> {
        self.find_outside(text, parts, is_written)
    }

    fn find_outside(&self, text: &str, parts: &[Range<usize>], counts: impl Fn(&Needle) -> bool) -> Option<&str> {
        let outside = |(start, end): (usize, usize)| !parts.iter().any(|part| part.start <= start && end <= part.end);
        let here = self.spots(text, &counts).into_iter().find(|(start, end, _)| outside((*start, *end)));
        let decoded = || self.agent_views(text).into_iter().find_map(|view| self.spots(&view.text, &counts).into_iter().find(|(start, end, _)| outside(view.source_range(*start, *end))));
        here.or_else(decoded).map(|(_, _, needle)| needle.name.as_str())
    }

    /// `find_guess` for the values that `before` did not know.
    pub(crate) fn find_new_guess(&self, text: &str, before: &SecretSet) -> Option<String> {
        self.unknown_to(before).find_guess(text).map(String::from)
    }

    /// `text` with `instead` in place of the secret `value` (`Needle::value`), where it stands undisguised.
    pub(crate) fn without(&self, text: &str, value: u64, instead: &str) -> String {
        let (mut out, mut done) = (String::new(), 0);
        let mut spots = self.spots(text, |needle| needle.value == value);
        spots.sort_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
        for (start, end, _) in spots {
            if start >= done {
                out.push_str(&text[done..start]);
                out.push_str(instead);
                done = end;
            }
        }
        out + &text[done..]
    }

    /// The name a value has here: another variable with the same value may have given it.
    pub(crate) fn name_of(&self, value: &str) -> Option<&str> {
        self.needles.iter().find(|needle| needle.text == value).map(|needle| needle.name.as_str())
    }

    /// The short secrets in `text`. One that is seen in several readings of it counts as often as in the one that has
    /// most of it.
    pub(crate) fn short_secrets_in(&self, text: &str) -> Held<'_> {
        self.held_in(text, is_short)
    }

    /// `short_secrets_in` with the long ones. For what hooks make: an agent may let one put a candidate together.
    pub(crate) fn secrets_held_in(&self, text: &str) -> Held<'_> {
        self.held_in(text, is_secret)
    }

    /// The names of the long secret `value` (`Needle::value`); none when it is short.
    pub(crate) fn names_of_long(&self, value: u64) -> BTreeSet<&str> {
        self.needles.iter().filter(|needle| needle.value == value && !needle.guessable).map(|needle| needle.name.as_str()).collect()
    }

    fn held_in(&self, text: &str, counts: impl Fn(&Needle) -> bool) -> Held<'_> {
        let mut most = Held::new();
        let views = self.agent_views(text);
        for reading in [text].into_iter().chain(views.iter().map(|view| view.text.as_str())) {
            let mut here = Held::new();
            self.spots(reading, &counts).into_iter().for_each(|(_, _, needle)| here.entry(needle.value).or_insert((0, &needle.name)).0 += 1);
            for (value, (times, name)) in here {
                let known = most.entry(value).or_insert((0, name));
                known.0 = known.0.max(times);
            }
        }
        most
    }
}

#[cfg(test)]
mod tests {
    use crate::environment_store::{EnvVar, Environment};
    use crate::literal_request_secrets::{Supplied, guessed_secret};
    use crate::request_model::{AuthConfig, RequestDoc};
    use crate::secret_mask::SecretSet;
    use crate::secret_mask_views::nested_views;

    fn known() -> SecretSet {
        let mut known = SecretSet::default();
        known.add_all([("pin", "1111"), ("ring", "abab"), ("word", "gr\u{fc}n+1 x"), ("long", "0123456789abcdef0123")].into_iter());
        known
    }

    #[test]
    fn time_forgives_only_hits_on_values_of_eight_characters_or_more() {
        let mut known = known();
        known.add_all([("seven", "1234567"), ("eight", "12345678")].into_iter());
        assert_eq!(["pin", "seven", "eight", "long", "unknown"].map(|name| known.is_forgivable(name)), [false, false, true, true, false]);
        // The pair of a Basic login is as good as the secret in it.
        known.add_basic_pair("me", "0123456789abcdef0123");
        known.add_basic_pair("me", "1234567");
        assert!(known.is_forgivable("long") && !known.is_forgivable("seven"));
        // The same name in another environment, with a short value.
        known.add("long", "7654");
        assert!(!known.is_forgivable("long"));
    }

    /// Long texts are searched in another way than short ones.
    #[test]
    fn a_long_text_gives_the_same_places_as_a_short_one() {
        let known = known();
        let short = "11111 \u{1d11e}ababab gr\u{fc}n+1 x MTExMQ gr%C3%BCn%2B1%20x \\u0031111 0123456789abcdef0123 &#49;111 \u{e9}1111\u{e9}";
        let long = format!("{short}{}", " \u{e9}".repeat(3000));
        assert!(known.places(short).len() > 8);
        assert_eq!(known.places(&long), known.places(short));
        assert!(long.starts_with(short) && known.mask(&long).starts_with(&known.mask(short)));
        assert_eq!(known.find_guess(&long), known.find_guess(short));
        assert_eq!(known.short_secrets_in(&long), known.short_secrets_in(short));
    }

    /// Half escapes beside characters of several bytes, in every order.
    #[test]
    fn odd_text_is_read_without_a_panic() {
        let parts = ["%", "%E6", "%C3%BC", "\u{fc}", "\\", "\\u", "\\u00", "\\ud834", "&#", "&amp;", "&", ";", "+", "\u{1d11e}", "\u{3000}", "1111", "{{pin}}", "{{"];
        let known = known();
        let scope = Environment { variables: vec![EnvVar::new("pin", "\u{3000}\u{fc}1111\u{3000}")], ..Default::default() };
        for a in parts {
            for b in parts {
                for c in parts {
                    let text = [a, b, c, a].concat();
                    for view in nested_views(&text, true) {
                        let places: Vec<usize> = view.text.char_indices().map(|(at, _)| at).chain([view.text.len()]).collect();
                        assert!(places.iter().all(|at| text.is_char_boundary(view.source_range(0, *at).1)), "{text}");
                    }
                    let doc = RequestDoc { url: text.clone(), auth: AuthConfig::Bearer { token: text.clone() }, ..Default::default() };
                    let _ = (guessed_secret(&doc, &scope, &known, Supplied { inline: Some(&doc), base_url: "" }), known.mask(&text));
                }
            }
        }
    }
}
