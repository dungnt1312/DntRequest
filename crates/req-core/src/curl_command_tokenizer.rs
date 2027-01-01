//! Splits a pasted cURL command into words the way bash does: `'…'`, `"…"`, `$'…'`, backslash
//! escapes, and `\`, `^` or `` ` `` at the end of a line as a continuation. Text escaped for cmd
//! (`^"…^"`, the browsers' "Copy as cURL (cmd)") is unescaped first.

use anyhow::{Result, bail};
use std::iter::Peekable;
use std::str::Chars;

pub fn tokenize(text: &str) -> Result<Vec<String>> {
    let mut text = text.replace("\r\n", "\n");
    if text.find(['"', '\'']).is_some_and(|at| text[at..].starts_with('"') && text[..at].ends_with('^')) {
        text = without_cmd_carets(&text);
    }
    let mut words = Vec::new();
    // `None` between words, so that `''` still yields an empty word.
    let mut word: Option<String> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => words.extend(word.take()),
            '^' | '`' if chars.next_if_eq(&'\n').is_some() => {}
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some(next) => word.get_or_insert_default().push(next),
            },
            '\'' => single_quoted(&mut chars, word.get_or_insert_default())?,
            '"' => double_quoted(&mut chars, word.get_or_insert_default())?,
            '$' if chars.next_if_eq(&'\'').is_some() => ansi_quoted(&mut chars, word.get_or_insert_default())?,
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// `^x` is `x` and `^` at the end of a line joins it with the next; an empty line after that is how
/// cmd writes a line break.
fn without_cmd_carets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '^' => match chars.next() {
                Some('\n') => out.extend(chars.next_if_eq(&'\n')),
                next => out.extend(next),
            },
            c => out.push(c),
        }
    }
    out
}

fn unterminated() -> anyhow::Error {
    anyhow::anyhow!("the cURL command is missing a closing quote")
}

fn single_quoted(chars: &mut Peekable<Chars>, out: &mut String) -> Result<()> {
    for c in chars {
        if c == '\'' {
            return Ok(());
        }
        out.push(c);
    }
    Err(unterminated())
}

fn double_quoted(chars: &mut Peekable<Chars>, out: &mut String) -> Result<()> {
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok(()),
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(next @ ('"' | '\\' | '$' | '`')) => out.push(next),
                Some(next) => out.extend(['\\', next]),
                None => break,
            },
            c => out.push(c),
        }
    }
    Err(unterminated())
}

/// `$'…'` as written by browsers' "Copy as cURL" and by `to_curl`.
fn ansi_quoted(chars: &mut Peekable<Chars>, out: &mut String) -> Result<()> {
    while let Some(c) = chars.next() {
        match c {
            '\'' => return Ok(()),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(kind @ ('x' | 'u')) => {
                    let mut hex = String::new();
                    while hex.len() < if kind == 'x' { 2 } else { 4 } {
                        match chars.next_if(char::is_ascii_hexdigit) {
                            Some(digit) => hex.push(digit),
                            None => break,
                        }
                    }
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(decoded) => out.push(decoded),
                        None => bail!("the cURL command has an invalid escape sequence: \\{kind}{hex}"),
                    }
                }
                Some(next) => out.push(next),
                None => break,
            },
            c => out.push(c),
        }
    }
    Err(unterminated())
}
