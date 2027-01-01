//! The text of a body in the charset its `Content-Type` declares. A byte order mark wins over the header,
//! invalid bytes become U+FFFD. Without a declared charset, or with one nobody knows, the body is text only as
//! UTF-8. The bytes themselves are never changed.

use crate::http_response_data::ResponseData;
use crate::secret_mask::SecretSet;
use encoding_rs::{Decoder, Encoding, UTF_8};
use std::borrow::Cow;

pub struct BodyText<'a> {
    pub text: Cow<'a, str>,
    /// What it was decoded from, when that changed anything: as the server wrote it, or as the byte order mark says.
    pub charset: Option<String>,
}

/// `complete` = these are all bytes; else a character cut off at the end is left out.
fn as_utf8(bytes: &[u8], complete: bool) -> Option<BodyText<'_>> {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if !complete && error.error_len().is_none() => std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    Some(BodyText { text: Cow::Borrowed(text), charset: None })
}

fn decode(encoding: &'static Encoding, bytes: &[u8], complete: bool) -> String {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut text = String::new();
    feed(&mut decoder, bytes, &mut text, complete);
    text
}

fn feed(decoder: &mut Decoder, bytes: &[u8], text: &mut String, last: bool) {
    text.reserve(decoder.max_utf8_buffer_length(bytes.len()).unwrap_or(bytes.len()));
    let mut rest = bytes;
    loop {
        let (result, read, _) = decoder.decode_to_string(rest, text, last);
        rest = &rest[read..];
        match result {
            encoding_rs::CoderResult::InputEmpty => return,
            encoding_rs::CoderResult::OutputFull => text.reserve(rest.len() + 64),
        }
    }
}

impl ResponseData {
    /// The declared charset and its name as the server wrote it.
    fn declared_encoding(&self) -> Option<(&'static Encoding, &str)> {
        // Event streams are UTF-8 whatever they say, and the summary of one is the app's own text.
        if self.stream.is_some() || self.content_type().as_deref() == Some("text/event-stream") {
            return None;
        }
        let value = self.header_values("content-type").next()?;
        let (_, name) = value.split(';').skip(1).filter_map(|part| part.split_once('=')).find(|(key, _)| key.trim().eq_ignore_ascii_case("charset"))?;
        let name = name.trim().trim_matches(['"', '\'']).trim();
        Encoding::for_label_no_replacement(name.as_bytes()).map(|encoding| (encoding, name))
    }

    /// The encoding, where the text starts and the text.
    fn decoded_as<'a>(&self, declared: Option<(&'static Encoding, &str)>, bytes: &'a [u8], complete: bool) -> Option<(&'static Encoding, usize, BodyText<'a>)> {
        let (declared, name) = declared?;
        let (encoding, name, start) = match Encoding::for_bom(bytes) {
            // Kept in the text, as in a UTF-8 body without a charset.
            Some((marked, _)) if marked == UTF_8 => (marked, marked.name(), 0),
            Some((marked, mark)) => (marked, marked.name(), mark),
            None => (declared, name, 0),
        };
        // A body that says UTF-8 and is not is most often no text at all.
        if encoding == UTF_8 && (declared == UTF_8 || as_utf8(bytes, complete).is_some()) {
            return None;
        }
        let text = decode(encoding, &bytes[start..], complete);
        // Bytes that were ASCII all along; or no text: no viewer can show a zero byte.
        if text.as_bytes() == bytes || text.contains('\0') {
            return None;
        }
        Some((encoding, start, BodyText { text: Cow::Owned(text), charset: Some(name.to_string()) }))
    }

    /// `bytes` = the body or its start (then not `complete`). `None` when it is not text.
    pub(crate) fn text_of<'a>(&self, bytes: &'a [u8], complete: bool) -> Option<BodyText<'a>> {
        if self.text_withheld {
            return None;
        }
        let declared = self.declared_encoding().filter(|_| !self.charset_refused);
        self.decoded_as(declared, bytes, complete).map(|(_, _, text)| text).or_else(|| as_utf8(bytes, complete))
    }

    /// The text of the part held in memory; a character cut off at its end is left out. `None` when it is not text.
    pub fn head_text(&self) -> Option<Cow<'_, str>> {
        self.text_of(&self.body, self.file.is_none()).map(|body| body.text)
    }

    pub(crate) fn head_as_utf8(&self) -> Option<Cow<'_, str>> {
        as_utf8(&self.body, self.file.is_none()).filter(|_| !self.text_withheld).map(|body| body.text)
    }

    /// A wrong charset turns a secret into other characters that anybody can turn back, and an agent may be able to
    /// make a server declare one. So the charset is believed only when every place where the bytes, read as UTF-8,
    /// show a secret has the same text at the same place once decoded. Counting would not do: one place that only
    /// the decoded text shows would make up for a disguised one.
    pub(crate) fn reading_for(&self, secrets: &SecretSet) -> Reading {
        if secrets.is_empty() || self.declared_encoding().is_none() {
            return Reading::Declared;
        }
        let Ok(bytes) = self.full_body() else { return Reading::Nothing };
        let Some((encoding, start, body)) = self.decoded_as(self.declared_encoding(), &bytes, true) else { return Reading::Declared };
        // No byte keeps its meaning (UTF-16), or only until the next escape (ISO-2022-JP): one hit is enough.
        let strict = !encoding.is_ascii_compatible();
        let places = places_in(&bytes[start..], secrets);
        if places.is_empty() || !strict && all_in_place(encoding, &bytes[start..], &body.text, &places) {
            return Reading::Declared;
        }
        // Written in this charset a secret can be plain ASCII to look at, or characters of another one: then the bytes
        // disguise it as well.
        let only_decoded = secrets.places(&body.text).into_iter().any(|(start, end)| strict || !body.text[start..end].is_ascii());
        if only_decoded { Reading::Nothing } else { Reading::AsUtf8 }
    }

    /// Call with everything known to be secret before anybody but the user reads the body.
    pub(crate) fn check_charset(&mut self, secrets: &SecretSet) {
        let reading = self.reading_for(secrets);
        self.charset_refused |= reading != Reading::Declared;
        self.text_withheld |= reading == Reading::Nothing;
    }

    /// Every text the body can be read as, for a search: also those nobody is shown.
    pub(crate) fn all_readings(&self) -> Vec<Cow<'_, str>> {
        let complete = self.file.is_none();
        let decoded = self.decoded_as(self.declared_encoding(), &self.body, complete).map(|(_, _, body)| body.text);
        [String::from_utf8_lossy(&self.body)].into_iter().chain(decoded).collect()
    }
}

/// How a body may be read by anybody but the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    Declared,
    AsUtf8,
    /// Either reading shows a secret in a form no mask finds.
    Nothing,
}

/// Where the bytes, read as UTF-8, show a secret.
fn places_in(bytes: &[u8], secrets: &SecretSet) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    for chunk in bytes.utf8_chunks() {
        found.extend(secrets.places(chunk.valid()).into_iter().map(|(start, end)| (at + start, at + end)));
        at += chunk.valid().len() + chunk.invalid().len();
    }
    found
}

/// Whether the bytes of each place (in order of their start) are the same text in `decoded`.
fn all_in_place(encoding: &'static Encoding, bytes: &[u8], decoded: &str, places: &[(usize, usize)]) -> bool {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let (mut before, mut fed) = (String::new(), 0);
    places.iter().all(|&(start, end)| {
        feed(&mut decoder, &bytes[fed..start], &mut before, false);
        fed = start;
        // A lead byte that waits for its second one is not in `before`, so the text there is another one.
        decoded.as_bytes().get(before.len()..).is_some_and(|rest| rest.starts_with(&bytes[start..end]))
    })
}
