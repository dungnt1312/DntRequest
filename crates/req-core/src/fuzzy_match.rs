//! Fuzzy text matching for quick open and the command palette: case- and accent-insensitive,
//! ranked exact > prefix > start of a word > inside a word > scattered letters, with the matched
//! byte ranges for highlighting.

use crate::text_search::fold_lower;
use std::ops::Range;

/// Longer texts are only matched against their first part (long URLs).
const MAX_CHARS: usize = 300;
const EXACT: i32 = 10_000;
const PREFIX: i32 = 8_000;
const WORD_START: i32 = 6_000;
const INSIDE: i32 = 4_000;
const SCATTERED: i32 = 1_000;
/// Scattered matches: bonus for a letter right after the previous one, and for one starting a word.
const CONSECUTIVE_BONUS: i32 = 15;
const WORD_BONUS: i32 = 10;

/// A text prepared once, matched on every keystroke.
#[derive(Clone, Debug, Default)]
pub struct Haystack {
    chars: Vec<char>,
    /// Byte offset of every char, then of the end.
    offsets: Vec<usize>,
    word_start: Vec<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FuzzyMatch {
    /// Higher is better.
    pub score: i32,
    /// Indexes of the matched chars, ascending.
    pub positions: Vec<usize>,
}

/// The words of a query, folded the way `Haystack` folds its text.
pub fn query_words(query: &str) -> Vec<Vec<char>> {
    query.split_whitespace().map(|word| word.chars().map(fold_lower).collect()).collect()
}

impl Haystack {
    pub fn new(text: &str) -> Self {
        let mut out = Haystack::default();
        let mut previous: Option<char> = None;
        for (offset, c) in text.char_indices().take(MAX_CHARS) {
            let start = c.is_alphanumeric() && previous.is_none_or(|p| !p.is_alphanumeric() || (p.is_lowercase() && c.is_uppercase()));
            out.chars.push(fold_lower(c));
            out.offsets.push(offset);
            out.word_start.push(start);
            previous = Some(c);
        }
        out.offsets.push(text.char_indices().nth(MAX_CHARS).map_or(text.len(), |(offset, _)| offset));
        out
    }

    /// Best match of one folded word; `None` when its letters are not all there in order.
    pub fn find(&self, word: &[char]) -> Option<FuzzyMatch> {
        let (n, m) = (self.chars.len(), word.len());
        if m == 0 {
            return Some(FuzzyMatch { score: 0, positions: Vec::new() });
        }
        if m > n || !self.is_subsequence(word) {
            return None;
        }
        self.contiguous(word).or_else(|| Some(self.scattered(word)))
    }

    fn is_subsequence(&self, word: &[char]) -> bool {
        let mut rest = self.chars.iter();
        word.iter().all(|w| rest.any(|c| c == w))
    }

    fn contiguous(&self, word: &[char]) -> Option<FuzzyMatch> {
        let (n, m) = (self.chars.len(), word.len());
        let mut inside = None;
        let mut at_word = None;
        for at in 0..=n - m {
            if self.chars[at] != word[0] || self.chars[at..at + m] != *word {
                continue;
            }
            if self.word_start[at] || at == 0 {
                at_word = Some(at);
                break;
            }
            inside.get_or_insert(at);
        }
        let (at, tier) = match (at_word, inside) {
            (Some(0), _) if m == n => (0, EXACT),
            (Some(0), _) => (0, PREFIX),
            (Some(at), _) => (at, WORD_START),
            (None, Some(at)) => (at, INSIDE),
            (None, None) => return None,
        };
        Some(FuzzyMatch { score: tier - at as i32 - n as i32, positions: (at..at + m).collect() })
    }

    /// Letters spread over the text: the placement with the most consecutive and word-start
    /// letters (dynamic programming over (query letter, text position)).
    fn scattered(&self, word: &[char]) -> FuzzyMatch {
        const NONE: i32 = i32::MIN / 2;
        let (n, m) = (self.chars.len(), word.len());
        let mut score = vec![NONE; n * m];
        let mut from = vec![0usize; n * m];
        for i in 0..m {
            // Best (previous score + its position) seen at least two places back: a gap costs 1 per char.
            let mut best = (NONE, 0usize);
            for j in 0..n {
                if i > 0 && j >= 2 {
                    let k = j - 2;
                    let value = score[(i - 1) * n + k].saturating_add(k as i32);
                    if value > best.0 {
                        best = (value, k);
                    }
                }
                if self.chars[j] != word[i] {
                    continue;
                }
                let bonus = if self.word_start[j] { WORD_BONUS } else { 0 };
                let (value, parent) = if i == 0 {
                    (-(j.min(20) as i32), 0)
                } else {
                    let gap = if best.0 > NONE / 2 { (best.0 - (j as i32 - 1), best.1) } else { (NONE, 0) };
                    let next = if j > 0 && score[(i - 1) * n + j - 1] > NONE / 2 { (score[(i - 1) * n + j - 1] + CONSECUTIVE_BONUS, j - 1) } else { (NONE, 0) };
                    if next.0 >= gap.0 { next } else { gap }
                };
                if value > NONE / 2 {
                    score[i * n + j] = value + bonus;
                    from[i * n + j] = parent;
                }
            }
        }
        let last = (0..n).max_by_key(|&j| (score[(m - 1) * n + j], n - j)).unwrap_or(0);
        let mut positions = vec![last; m];
        for i in (1..m).rev() {
            positions[i - 1] = from[i * n + positions[i]];
        }
        let total = score[(m - 1) * n + last].clamp(-900, 2_000);
        FuzzyMatch { score: SCATTERED + total - (n as i32) / 4, positions }
    }

    /// Byte ranges of the matched chars, neighbours merged.
    pub fn byte_ranges(&self, positions: &[usize]) -> Vec<Range<usize>> {
        merge_ranges(positions.iter().map(|&p| self.offsets[p]..self.offsets[p + 1]).collect())
    }
}

/// Sorted, non-overlapping form of `ranges`.
pub fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// All words of `query` against one text: summed score and highlight ranges.
pub fn fuzzy_text(query: &str, text: &str) -> Option<(i32, Vec<Range<usize>>)> {
    let haystack = Haystack::new(text);
    let mut score = 0;
    let mut ranges = Vec::new();
    for word in query_words(query) {
        let found = haystack.find(&word)?;
        score += found.score;
        ranges.extend(haystack.byte_ranges(&found.positions));
    }
    Some((score, merge_ranges(ranges)))
}
