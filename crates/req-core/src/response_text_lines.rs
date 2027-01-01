//! A large text cut into display rows for a virtual list: every line, long ones in pieces.

use std::ops::Range;
use std::sync::Arc;

#[derive(Clone)]
pub struct TextRows {
    text: Arc<str>,
    /// Byte range of each row and the line number it starts (0 for a continuation).
    rows: Vec<(Range<usize>, u32)>,
}

impl TextRows {
    /// `width` is the most characters of one row.
    pub fn new(text: Arc<str>, width: usize) -> Self {
        let width = width.max(1);
        let mut rows = Vec::new();
        let mut start = 0;
        for (number, line) in text.split_inclusive('\n').enumerate() {
            let content = line.trim_end_matches(['\n', '\r']);
            let mut from = 0;
            loop {
                let piece = content[from..].char_indices().nth(width).map_or(content.len() - from, |(at, _)| at);
                rows.push((start + from..start + from + piece, if from == 0 { number as u32 + 1 } else { 0 }));
                from += piece;
                if from >= content.len() {
                    break;
                }
            }
            start += line.len();
        }
        Self { text, rows }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// (line number, or `None` for a continuation; text).
    pub fn row(&self, index: usize) -> Option<(Option<u32>, &str)> {
        let (range, number) = self.rows.get(index)?;
        Some(((*number > 0).then_some(*number), &self.text[range.clone()]))
    }
}
