//! Accent-insensitive Vietnamese search: "vo cuc" finds "Vo Cuc Kiem" written with its diacritics,
//! "dau truong" likewise. Build a `SearchKey` once per row (cache it), then `matches(query)` per keystroke.
//! A query matches when every word of it appears in the key (any order).

/// Base letter of a Vietnamese/Latin accented character (lowercase).
fn fold_char(c: char) -> char {
    const GROUPS: [(&str, char); 7] = [
        ("\u{e0}\u{e1}\u{1ea1}\u{1ea3}\u{e3}\u{e2}\u{1ea7}\u{1ea5}\u{1ead}\u{1ea9}\u{1eab}\u{103}\u{1eb1}\u{1eaf}\u{1eb7}\u{1eb3}\u{1eb5}", 'a'),
        ("\u{e8}\u{e9}\u{1eb9}\u{1ebb}\u{1ebd}\u{ea}\u{1ec1}\u{1ebf}\u{1ec7}\u{1ec3}\u{1ec5}", 'e'),
        ("\u{ec}\u{ed}\u{1ecb}\u{1ec9}\u{129}", 'i'),
        ("\u{f2}\u{f3}\u{1ecd}\u{1ecf}\u{f5}\u{f4}\u{1ed3}\u{1ed1}\u{1ed9}\u{1ed5}\u{1ed7}\u{1a1}\u{1edd}\u{1edb}\u{1ee3}\u{1edf}\u{1ee1}", 'o'),
        ("\u{f9}\u{fa}\u{1ee5}\u{1ee7}\u{169}\u{1b0}\u{1eeb}\u{1ee9}\u{1ef1}\u{1eed}\u{1eef}", 'u'),
        ("\u{1ef3}\u{fd}\u{1ef5}\u{1ef7}\u{1ef9}", 'y'),
        ("\u{111}", 'd'),
    ];
    for (letters, base) in GROUPS {
        if letters.contains(c) {
            return base;
        }
    }
    c
}

/// Lowercase, accent-free form of one character: maps every character to exactly one, so match
/// positions in folded text are positions in the original.
pub fn fold_lower(c: char) -> char {
    fold_char(c.to_lowercase().next().unwrap_or(c))
}

/// Lowercased, accent-free, punctuation \u{2192} space, single-spaced.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = true;
    for c in text.chars().flat_map(char::to_lowercase).map(fold_char) {
        if c.is_alphanumeric() {
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim_end().to_string()
}

/// Pre-normalized text of one searchable row (name + aliases joined).
#[derive(Debug, Clone, Default)]
pub struct SearchKey(String);

impl SearchKey {
    pub fn new<'a>(parts: impl IntoIterator<Item = &'a str>) -> Self {
        SearchKey(parts.into_iter().map(normalize).collect::<Vec<_>>().join(" | "))
    }

    /// `query` must already be normalized (`normalize`). Empty query matches everything.
    pub fn matches(&self, query: &str) -> bool {
        query.split(' ').filter(|w| !w.is_empty()).all(|w| self.0.contains(w))
    }

    /// Like `matches`, but every query word must start a word of the key ("ma" finds Malzahar or
    /// Mariachi, not names with "ma" in the middle): what the Comps list filter uses.
    pub fn matches_word_starts(&self, query: &str) -> bool {
        query.split(' ').filter(|w| !w.is_empty()).all(|q| self.0.split([' ', '|']).any(|w| w.starts_with(q)))
    }

    /// Higher = better: exact word start beats substring; used to rank palette results.
    pub fn score(&self, query: &str) -> u32 {
        if query.is_empty() || !self.matches(query) {
            return 0;
        }
        let starts = self.0.starts_with(query) as u32 * 4;
        let word_start = self.0.split([' ', '|']).any(|w| w.starts_with(query)) as u32 * 2;
        1 + starts + word_start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_vietnamese_and_matches_words() {
        assert_eq!(normalize("V\u{f4} C\u{1ef1}c Ki\u{1ebf}m"), "vo cuc kiem");
        assert_eq!(normalize("  \u{110}\u{1ea5}u-Tr\u{1b0}\u{1edd}ng  Ch\u{e2}n L\u{fd}! "), "dau truong chan ly");
        let key = SearchKey::new(["V\u{f4} C\u{1ef1}c Ki\u{1ebf}m", "Ki\u{1ebf}m B.F."]);
        assert!(key.matches(&normalize("vo cuc")));
        assert!(key.matches(&normalize("kiem vo")));
        assert!(key.matches(&normalize("V\u{d4} C\u{1ef0}C")));
        assert!(!key.matches(&normalize("cung xanh")));
        assert!(key.matches(""));
        assert!(SearchKey::new(["Jhin"]).score("jh") > SearchKey::new(["C\u{1ed5} \u{110}i\u{1ec3}n Jhin"]).score("jh"));
    }

    #[test]
    fn word_start_matching_ignores_mid_word_hits() {
        let key = SearchKey::new(["Ashe D\u{169}ng S\u{129}", "Garen", "N\u{1b0}\u{1edb}c M\u{1eaf}t N\u{1eef} Th\u{1ea7}n"]);
        assert!(key.matches_word_starts("ash"));
        assert!(key.matches_word_starts("dung si"));
        assert!(key.matches_word_starts("mat"));
        assert!(!key.matches_word_starts("she"));
        assert!(!key.matches_word_starts("ren"));
        assert!(key.matches_word_starts(""));
    }
}
