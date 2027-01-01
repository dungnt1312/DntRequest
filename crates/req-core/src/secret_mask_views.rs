//! Text as a reader would see it after decoding, with every decoded byte tied to the place it came
//! from: a secret written as `ab\/cd`, `\u0041bc`, `a&amp;b` or `%41bc` is found in the decoded
//! view and replaced in the original text.

use std::ops::Range;

pub(crate) struct View {
    pub text: String,
    /// For every byte of `text` (and its end) the byte offset in the original.
    starts: Vec<u32>,
}

impl View {
    /// `next(rest)` decodes one escape at the start of `rest`: its character and source length.
    fn build(source: &str, marker: char, next: impl Fn(&str) -> Option<(char, usize)>) -> Option<View> {
        if !source.contains(marker) || u32::try_from(source.len()).is_err() {
            return None;
        }
        let mut view = View { text: String::with_capacity(source.len()), starts: Vec::with_capacity(source.len() + 1) };
        let (mut at, mut changed) = (0, false);
        while let Some(here) = source[at..].find(marker).map(|found| at + found) {
            view.copy(source, at..here);
            at = match next(&source[here..]) {
                Some((c, length)) => {
                    changed = true;
                    view.text.push(c);
                    view.starts.resize(view.text.len(), here as u32);
                    here + length
                }
                None => {
                    view.copy(source, here..here + marker.len_utf8());
                    here + marker.len_utf8()
                }
            };
        }
        view.copy(source, at..source.len());
        view.starts.push(source.len() as u32);
        changed.then_some(view)
    }

    fn copy(&mut self, source: &str, part: Range<usize>) {
        self.starts.extend(part.start as u32..part.end as u32);
        self.text.push_str(&source[part]);
    }

    /// The part of the original behind `text[start..end]`.
    pub fn source_range(&self, start: usize, end: usize) -> (usize, usize) {
        (self.starts[start] as usize, self.starts[end] as usize)
    }

    /// `inner`, a view of this one's text, tied to the original.
    fn through(&self, mut inner: View) -> View {
        inner.starts.iter_mut().for_each(|start| *start = self.starts[*start as usize]);
        inner
    }

    /// This view decoded once more.
    fn again(&self) -> Option<View> {
        Some(self.through(json_view(&self.text)?))
    }
}

fn hex(text: &str, from: usize, digits: usize) -> Option<u32> {
    let part = text.get(from..from + digits)?;
    part.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u32::from_str_radix(part, 16).ok()).flatten()
}

/// `\/`, `\n`, `\u0041` (with surrogate pairs) and `\x41`.
fn json_escape(rest: &str) -> Option<(char, usize)> {
    Some(match rest[1..].chars().next()? {
        c @ ('"' | '\\' | '/' | '\'') => (c, 2),
        'n' => ('\n', 2),
        'r' => ('\r', 2),
        't' => ('\t', 2),
        'b' => ('\u{8}', 2),
        'f' => ('\u{c}', 2),
        'x' => (char::from_u32(hex(rest, 2, 2)?)?, 4),
        'u' => {
            let high = hex(rest, 2, 4)?;
            if let Some(c) = char::from_u32(high) {
                return Some((c, 6));
            }
            let low = rest.get(6..8).filter(|m| *m == "\\u").and_then(|_| hex(rest, 8, 4)).filter(|low| (0xdc00..0xe000).contains(low))?;
            (char::from_u32(0x10000 + ((high & 0x3ff) << 10) + (low & 0x3ff))?, 12)
        }
        _ => return None,
    })
}

fn html_entity(rest: &str) -> Option<(char, usize)> {
    let end = rest.bytes().take(12).position(|b| b == b';')?;
    let c = match &rest[1..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        name => {
            let number = name.strip_prefix('#')?;
            char::from_u32(match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            })?
        }
    };
    Some((c, end + 1))
}

/// The `%XX` triples of one character.
fn percent_escape(rest: &str) -> Option<(char, usize)> {
    let mut bytes = [0u8; 4];
    for count in 0..4 {
        let at = count * 3;
        rest.get(at..at + 1).filter(|mark| *mark == "%")?;
        bytes[count] = hex(rest, at + 1, 2)? as u8;
        if let Ok(text) = std::str::from_utf8(&bytes[..=count]) {
            return Some((text.chars().next()?, at + 3));
        }
    }
    None
}

fn json_view(source: &str) -> Option<View> {
    View::build(source, '\\', json_escape)
}

/// The layers of escapes looked through in what an agent wrote: one that a server decodes, and the two that `views` may
/// see through in its answer.
const AGENT_LAYERS: usize = 3;

/// `views` for text an agent wrote, which may be escaped several times and in different ways. `plus`: also with a space
/// for each `+`, as in a query.
pub(crate) fn nested_views(source: &str, plus: bool) -> Vec<View> {
    let layer = |text: &str| views(text).into_iter().chain(plus.then(|| View::build(text, '+', |_| Some((' ', 1)))).flatten()).collect::<Vec<_>>();
    let mut found = layer(source);
    let mut from = 0;
    for _ in 1..AGENT_LAYERS {
        let last = from..found.len();
        from = found.len();
        for at in last {
            for inner in layer(&found[at].text) {
                // Most orders of decoding give the same text.
                if found.iter().all(|other| other.text != inner.text) {
                    let view = found[at].through(inner);
                    found.push(view);
                }
            }
        }
    }
    found
}

/// Every decoded reading of `source` that differs from it.
pub(crate) fn views(source: &str) -> Vec<View> {
    let mut found = Vec::new();
    if let Some(view) = json_view(source) {
        // JSON inside a JSON string.
        found.extend(view.again());
        found.push(view);
    }
    found.extend(View::build(source, '&', html_entity));
    found.extend(View::build(source, '%', percent_escape));
    found
}
