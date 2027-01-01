//! The output of a hook whose switch "Show output to agents (secrets masked)" the user turned on, made fit for an agent. It
//! may have read secrets, so besides the mask two things apply: values that went out or came back with `send` are hidden, and
//! a line that still holds a run of characters as encodings make them is left out, since a mask does not know a value that
//! was turned into another form. What a script cuts into short pieces gets through: the switch says so.

use crate::hook_engine_report::DERIVED;
use crate::hook_engine_types::HookResponse;
use crate::secret_mask::{MIN_MASKED_SECRET, SecretSet};
use serde_json::Value;
use std::collections::BTreeSet;

pub(crate) const ENCODED_LINE: &str = "(line not shown: it looks like an encoded value)";
/// Name of what a mask puts in the place of such a value, and that of a short one.
const EXCHANGED: &str = "value of send";
const SHORT_VALUE: &str = "{{value of send}}";
/// A run this long of Base64, hexadecimal or URL-safe characters may be an encoded value.
const ENCODED_CHARS: usize = 16;
/// Each value is searched in many spellings. With more, nothing of the output is shown.
const MAX_VALUES: usize = 3000;
const MAX_BYTES: usize = 1 << 20;

/// What the hooks of one send passed to `send` and got back. Holds real values, so it has no `Debug`.
#[derive(Default)]
pub(crate) struct ExchangedValues {
    values: BTreeSet<String>,
    bytes: usize,
    pub too_many: bool,
}

impl ExchangedValues {
    fn add(&mut self, value: &str) {
        let value = value.trim();
        if !value.is_empty() && !self.too_many && self.values.insert(value.to_string()) {
            self.bytes += value.len();
            self.too_many = self.values.len() > MAX_VALUES || self.bytes > MAX_BYTES;
        }
    }

    fn add_json(&mut self, value: &Value) {
        match value {
            Value::String(text) => self.add_text(text),
            Value::Number(number) => self.add(&number.to_string()),
            Value::Array(items) => items.iter().for_each(|item| self.add_json(item)),
            Value::Object(fields) => {
                for (key, field) in fields {
                    // A plain word names a field; anything else may be a value, as in `{"ann@shop.test": …}`.
                    if key.contains(|c: char| !c.is_alphabetic() && !"_-".contains(c)) {
                        self.add_text(key);
                    }
                    self.add_json(field);
                }
            }
            Value::Null | Value::Bool(_) => {}
        }
    }

    /// All of it, and its parts: a script may print one of them.
    fn add_text(&mut self, text: &str) {
        self.add(text);
        let parts = text.split(|c: char| c.is_whitespace() || "\"'`<>()[]{},;=&?".contains(c));
        parts.filter(|part| part.chars().count() >= MIN_MASKED_SECRET).for_each(|part| self.add(part));
    }

    fn add_body(&mut self, text: &str) {
        match serde_json::from_str::<Value>(text) {
            Ok(json) => {
                self.add(text);
                self.add_json(&json);
            }
            Err(_) => self.add_text(text),
        }
    }

    pub fn note_sent(&mut self, vars: &[(String, String)]) {
        vars.iter().for_each(|(_, value)| self.add_body(value));
    }

    pub fn note_received(&mut self, response: &HookResponse) {
        response.headers.iter().for_each(|(_, value)| self.add_text(value));
        self.add_body(&response.body);
    }
}

/// Everything that is hidden in such an output.
pub(crate) struct OutputCleaner {
    known: SecretSet,
    /// The words of values that are too short for the mask.
    short: BTreeSet<String>,
    names: BTreeSet<String>,
}

fn is_encoding_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "+/=-_".contains(c)
}

fn has_encoded_run(text: &str) -> bool {
    text.split(|c: char| !is_encoding_char(c)).any(|run| run.len() >= ENCODED_CHARS)
}

impl OutputCleaner {
    pub fn new(mut known: SecretSet, exchanged: &ExchangedValues) -> Self {
        // The name of a secret says more than that it was sent.
        let mut sent = SecretSet::default();
        sent.add_all(exchanged.values.iter().map(|value| (EXCHANGED, value.as_str())));
        known.merge(sent);
        let names = known.needles.iter().map(|needle| needle.name.clone()).chain([DERIVED.to_string(), EXCHANGED.to_string()]).collect();
        let too_short = exchanged.values.iter().filter(|value| value.chars().count() < MIN_MASKED_SECRET);
        // `-42` and `1.5` too are looked for word by word.
        let short = too_short.flat_map(|value| value.split(|c: char| !c.is_alphanumeric())).filter(|word| !word.is_empty()).map(String::from).collect();
        Self { known, short, names }
    }

    /// Where the first name that the mask put into `text` begins and ends, with its braces.
    fn first_name(&self, text: &str) -> Option<(usize, usize)> {
        text.match_indices("{{").find_map(|(at, _)| {
            let length = text[at + 2..].find("}}")?;
            self.names.contains(&text[at + 2..at + 2 + length]).then_some((at, at + length + 4))
        })
    }

    /// One too short to search for is hidden where it stands alone. `masked` has been masked: hiding a word of a longer
    /// value first would keep the mask from finding the rest of it.
    fn hide_short(&self, masked: &str) -> String {
        if self.short.is_empty() {
            return masked.to_string();
        }
        let (mut out, mut rest) = (String::new(), masked);
        while let Some((start, end)) = self.first_name(rest) {
            self.hide_words(&rest[..start], &mut out);
            out.push_str(&rest[start..end]);
            rest = &rest[end..];
        }
        self.hide_words(rest, &mut out);
        out
    }

    fn hide_words(&self, text: &str, out: &mut String) {
        let mut word = String::new();
        let end = |word: &mut String, out: &mut String| {
            out.push_str(if self.short.contains(word.as_str()) { SHORT_VALUE } else { word.as_str() });
            word.clear();
        };
        for c in text.chars() {
            if c.is_alphanumeric() {
                word.push(c);
            } else {
                end(&mut word, &mut *out);
                out.push(c);
            }
        }
        end(&mut word, out);
    }

    /// Without the names the mask put in; anything else in braces the script wrote itself.
    fn without_names(&self, line: &str) -> String {
        self.names.iter().fold(line.to_string(), |line, name| if line.contains("{{") { line.replace(&format!("{{{{{name}}}}}"), " ") } else { line })
    }

    /// Masked, then line by line.
    pub fn clean(&self, text: &str) -> String {
        // The mask first, over all of it: a value may have line breaks.
        let masked = self.hide_short(&self.known.mask(text));
        let line = |line: &str| if has_encoded_run(&self.without_names(line)) { ENCODED_LINE.to_string() } else { line.to_string() };
        masked.split('\n').map(line).collect::<Vec<_>>().join("\n")
    }

    /// Names of variables. One that stands in the script itself was read by the user; one the script made up may be anything.
    pub fn clean_names(&self, names: &[String], script: &str) -> Vec<String> {
        names.iter().map(|name| if script.contains(name.as_str()) { self.known.mask(name) } else { self.clean(name) }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaner(exchanged: &ExchangedValues) -> OutputCleaner {
        let mut known = SecretSet::default();
        known.add("a_long_name_of_a_token", "tok-9f8e7d6c5b4a");
        OutputCleaner::new(known, exchanged)
    }

    #[test]
    fn a_line_with_an_encoded_run_is_left_out_and_the_others_stay() {
        let cleaner = cleaner(&ExchangedValues::default());
        let run = "abcdefghij012345";
        for hidden in [run.to_string(), format!("x: {run}."), format!("{{{{{run}}}}}"), "YWJj+/YWJjYWJj==".into(), "abc-def_ghi-jkl_mno".into()] {
            assert_eq!(cleaner.clean(&format!("before\n{hidden}\nafter")), format!("before\n{ENCODED_LINE}\nafter"), "{hidden}");
        }
        assert_eq!(cleaner.clean("fifteen chars: abcdefghij01234"), "fifteen chars: abcdefghij01234");
        assert_eq!(cleaner.clean("it is tok-9f8e7d6c5b4a"), "it is {{a_long_name_of_a_token}}", "the name of a secret is no encoded value");
    }

    #[test]
    fn what_send_exchanged_is_hidden_in_whole_and_in_parts() {
        let mut exchanged = ExchangedValues::default();
        exchanged.note_sent(&[("user".into(), "ann@shop.test".into())]);
        exchanged.note_received(&HookResponse { status: 200, headers: vec![("X-Next".into(), "page two2".into())], body: r#"{"id":42,"ok":true,"list":[{"name":"blue shirt"}]}"#.into(), time_ms: 1 });
        let cleaner = cleaner(&exchanged);
        for (text, shown) in [
            ("for ann@shop.test", "for {{value of send}}"),
            ("id 42, 420 or true", "id {{value of send}}, 420 or true"),
            ("a blue shirt", "a {{value of send}}"),
            ("next two2", "next {{value of send}}"),
        ] {
            assert_eq!(cleaner.clean(text), shown);
        }
    }

    /// A server that answers `1` must not break up a secret with a 1 in it, nor the name that stands for it.
    #[test]
    fn a_short_value_does_not_keep_a_longer_one_from_being_hidden() {
        let mut exchanged = ExchangedValues::default();
        exchanged.note_received(&HookResponse { status: 200, headers: Vec::new(), body: r#"{"n":1,"balance":-42,"rate":1.5}"#.into(), time_ms: 1 });
        let mut known = SecretSet::default();
        known.add("key-1", "pass-1-word");
        let cleaner = OutputCleaner::new(known, &exchanged);
        assert_eq!(cleaner.clean("it is pass-1-word or 1"), "it is {{key-1}} or {{value of send}}");
        assert_eq!(cleaner.clean("owes -42, not 420"), "owes -{{value of send}}, not 420");
        assert_eq!(cleaner.clean("rate 1.5"), "rate {{value of send}}.{{value of send}}");
    }

    #[test]
    fn a_field_name_that_is_a_value_is_hidden_and_a_plain_one_is_not() {
        let mut exchanged = ExchangedValues::default();
        exchanged.note_received(&HookResponse { status: 200, headers: Vec::new(), body: r#"{"users":{"ann@shop.test":true}}"#.into(), time_ms: 1 });
        assert_eq!(cleaner(&exchanged).clean("users: ann@shop.test"), "users: {{value of send}}");
    }

    #[test]
    fn too_much_to_hide_is_noticed() {
        let mut exchanged = ExchangedValues::default();
        let body = serde_json::json!((0..4000).collect::<Vec<u32>>()).to_string();
        exchanged.note_received(&HookResponse { status: 200, headers: Vec::new(), body: body.into(), time_ms: 1 });
        assert!(exchanged.too_many);
    }
}
