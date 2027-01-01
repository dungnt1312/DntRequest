//! How text is drawn that must be read before a yes, or that a script printed: every character in its place, and
//! whatever is invisible, reorders a line or looks like another letter as a mark that names it. Nothing is cut and
//! nothing can leave the view at the side: long lines are broken into rows here.

use crate::hook_approvals::WaitingHook;
use crate::hook_engine_types::HookLimits;
use crate::request_hooks::{HookSlot, is_no_script};
use crate::script_letter_scanner::Scanner;
use crate::text_diff::{DiffKind, diff_of};

/// Unchanged lines kept around a changed one.
const CONTEXT: usize = 2;
const TAB: usize = 4;
/// A longer row of blanks could push the rest of a line out of sight.
const MAX_BLANKS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    /// A mark in place of a character.
    pub odd: bool,
}

/// A line, or the part of one that fits into a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeLine {
    pub kind: DiffKind,
    /// On the first row of a line only. `None` on that = a remark of the app between the lines.
    pub number: Option<usize>,
    pub pieces: Vec<Piece>,
}

/// Drawn as itself in a text or a comment. A list of what is known to be harmless, so that whatever is invisible, moves
/// its neighbours, runs from right to left, is very wide or looks like an ASCII letter (Greek, Cyrillic, fullwidth) is a
/// mark without being named here.
fn is_plain(c: char) -> bool {
    let words = matches!(c, '\u{a1}'..='\u{ac}' | '\u{ae}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' | '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fe}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}');
    let signs = matches!(c, '\u{2010}'..='\u{2023}' | '\u{2026}' | '\u{2030}'..='\u{203a}' | '\u{20a0}'..='\u{20bf}' | '\u{2190}'..='\u{23ff}' | '\u{2500}'..='\u{27bf}' | '\u{3001}'..='\u{3011}');
    c.is_ascii_graphic() || words || signs || is_emoji(c)
}

fn is_emoji(c: char) -> bool {
    matches!(c, '\u{1f300}'..='\u{1f3fa}' | '\u{1f400}'..='\u{1f64f}' | '\u{1f680}'..='\u{1f6ff}' | '\u{1f900}'..='\u{1f9ff}')
}

/// At most, in letters of the code font.
fn width_of(c: char) -> usize {
    match c {
        _ if c.is_ascii() => 1,
        _ if is_emoji(c) => 3,
        _ => 2,
    }
}

fn push(pieces: &mut Vec<Piece>, text: &str, odd: bool) {
    match pieces.last_mut().filter(|last| last.odd == odd) {
        Some(last) => last.text.push_str(text),
        None => pieces.push(Piece { text: text.to_string(), odd }),
    }
}

fn push_blanks(pieces: &mut Vec<Piece>, blanks: &mut usize) {
    match std::mem::take(blanks) {
        0 => {}
        wide if wide > MAX_BLANKS => push(pieces, &format!("[{wide} spaces]"), true),
        some => push(pieces, &" ".repeat(some), false),
    }
}

fn pieces_of(line: &str, scanner: &mut Scanner) -> Vec<Piece> {
    let (mut pieces, mut blanks) = (Vec::new(), 0);
    for c in line.chars() {
        let is_code = scanner.step(c);
        if matches!(c, ' ' | '\t') {
            blanks += if c == '\t' { TAB } else { 1 };
            continue;
        }
        push_blanks(&mut pieces, &mut blanks);
        if !is_plain(c) || (is_code && !c.is_ascii()) {
            push(&mut pieces, &format!("\\u{{{:x}}}", c as u32), true);
        } else {
            push(&mut pieces, c.encode_utf8(&mut [0; 4]), false);
        }
    }
    push_blanks(&mut pieces, &mut blanks);
    scanner.step('\n');
    pieces
}

/// Only `\n` ends a line here. Any other line end is a mark, since a script may use it to end a comment.
fn all_pieces(text: &str, scanner: &mut Scanner) -> Vec<Vec<Piece>> {
    text.split('\n').map(|line| pieces_of(line, scanner)).collect()
}

fn numbered(lines: Vec<Vec<Piece>>) -> Vec<SafeLine> {
    lines.into_iter().enumerate().map(|(at, pieces)| SafeLine { kind: DiffKind::Same, number: Some(at + 1), pieces }).collect()
}

/// A text that is no script, such as what one printed.
pub fn plain_lines(text: &str) -> Vec<SafeLine> {
    numbered(all_pieces(text, &mut Scanner::of_text()))
}

pub fn script_lines(text: &str) -> Vec<SafeLine> {
    numbered(all_pieces(text, &mut Scanner::of_script()))
}

fn remark(text: String, odd: bool) -> SafeLine {
    SafeLine { kind: DiffKind::Same, number: None, pieces: vec![Piece { text, odd }] }
}

/// What was approved against what is there now, with the number each line has in its own text.
fn compared(approved: &str, now: &str) -> Vec<SafeLine> {
    let raw = |text| if is_no_script(text) { Vec::new() } else { text.split('\n').collect::<Vec<&str>>() };
    let drawn = |text| if is_no_script(text) { Vec::new() } else { all_pieces(text, &mut Scanner::of_script()) };
    let (mut old, mut new) = (drawn(approved).into_iter().zip(1..), drawn(now).into_iter().zip(1..));
    let line = |kind| {
        let was = if kind == DiffKind::Added { None } else { old.next() };
        let (pieces, number) = if kind == DiffKind::Removed { was } else { new.next() }.unwrap_or_default();
        SafeLine { kind, number: Some(number), pieces }
    };
    diff_of(&raw(approved), &raw(now)).into_iter().map(|line| line.kind).map(line).collect()
}

/// Far from a change only the number of lines is told.
fn folded(lines: Vec<SafeLine>) -> Vec<SafeLine> {
    let is_near = |at: usize| lines[at.saturating_sub(CONTEXT)..(at + CONTEXT + 1).min(lines.len())].iter().any(|line| line.kind != DiffKind::Same);
    let near: Vec<bool> = (0..lines.len()).map(is_near).collect();
    let mut shown = Vec::new();
    for group in lines.into_iter().zip(near).collect::<Vec<_>>().chunk_by(|a, b| a.1 == b.1) {
        match group {
            [(_, false), ..] => shown.push(remark(format!("({} unchanged)", if group.len() == 1 { "1 line".to_string() } else { format!("{} lines", group.len()) }), false)),
            near => shown.extend(near.iter().map(|(line, _)| line.clone())),
        }
    }
    shown
}

/// Such a script never runs, so there is nothing to say yes to.
pub fn is_too_long(script: &str) -> bool {
    script.len() > HookLimits::DEFAULT.script_bytes
}

/// A list of skipped hooks has a name on each line, quoted so that none can pass for two.
fn as_read(waiting: &WaitingHook, text: &str) -> String {
    let names = if waiting.place.slot() == HookSlot::Skip { serde_json::from_str::<Vec<String>>(text).ok() } else { None };
    names.map_or_else(|| text.to_string(), |names| names.iter().map(|name| serde_json::json!(name).to_string()).collect::<Vec<_>>().join("\n"))
}

/// What the user reads before the yes to `waiting`. `whole`: all of the text, also when only a part of it changed.
pub fn review_lines(waiting: &WaitingHook, whole: bool) -> Vec<SafeLine> {
    if is_too_long(&waiting.now) {
        return vec![remark(format!("{} KB: a hook may have {} KB. Make it shorter to approve it.", waiting.now.len() >> 10, HookLimits::DEFAULT.script_bytes >> 10), true)];
    }
    let now = as_read(waiting, &waiting.now);
    match &waiting.approved {
        Some(approved) if !whole || is_no_script(&now) => folded(compared(&as_read(waiting, approved), &now)),
        _ if is_no_script(&now) => vec![remark("(nothing)".into(), false)],
        _ => script_lines(&now),
    }
}

/// Breaks the lines into rows of at most `columns` letters.
pub fn rows_of(lines: &[SafeLine], columns: usize) -> Vec<SafeLine> {
    let columns = columns.max(3);
    let mut rows = Vec::new();
    for line in lines {
        let (mut number, mut pieces, mut used) = (line.number, Vec::new(), 0);
        for (c, odd) in line.pieces.iter().flat_map(|piece| piece.text.chars().map(|c| (c, piece.odd))) {
            let width = width_of(c);
            if used + width > columns {
                rows.push(SafeLine { kind: line.kind, number: number.take(), pieces: std::mem::take(&mut pieces) });
                used = 0;
            }
            push(&mut pieces, c.encode_utf8(&mut [0; 4]), odd);
            used += width;
        }
        rows.push(SafeLine { kind: line.kind, number, pieces });
    }
    rows
}
