//! Text with the matched parts of a search lit.

use crate::design_tokens::tokens;
use gpui_kit::*;
use std::ops::Range;

/// `ranges` are byte ranges of `text`, ascending and not overlapping.
pub fn highlighted(text: impl Into<SharedString>, ranges: &[Range<usize>], cx: &App) -> StyledText {
    let style = HighlightStyle { color: Some(tokens(cx).accent_text), font_weight: Some(FontWeight::BOLD), ..Default::default() };
    StyledText::new(text.into()).with_highlights(ranges.iter().map(|range| (range.clone(), style)))
}
