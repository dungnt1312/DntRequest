//! `{{variable}}` replacement for URLs, headers, bodies and auth fields. One pass only: a value
//! that itself contains `{{x}}` is inserted as written. Only a plain name is a variable: braces around
//! anything else are text, everywhere, so that a name can be printed without a second look.

pub use crate::environment_store::VarMap;
use anyhow::{Result, ensure};

const MAX_NAME: usize = 64;

/// Letters, digits, `_`, `.`, `-` and `$`, at most 64.
pub fn is_variable_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.$-".contains(&b))
}

pub(crate) fn ensure_variable_name(name: &str) -> Result<()> {
    ensure!(is_variable_name(name), "\"{}\" cannot be a variable name: use letters, digits, `_`, `.`, `-` and `$`, at most {MAX_NAME} characters", name.escape_debug());
    Ok(())
}

/// Names the app fills in itself: OAuth 2 tokens and the values made up for each send. Nothing else
/// may stand in their place.
pub(crate) fn is_reserved_name(name: &str) -> bool {
    let name = name.trim();
    name.starts_with('$') || name.get(..6).is_some_and(|start| start.eq_ignore_ascii_case("oauth_"))
}

pub(crate) fn ensure_own_name(name: &str) -> Result<()> {
    ensure!(!is_reserved_name(name), "\"{}\" is filled in by the app: names cannot start with `oauth_` or `$`", name.trim());
    Ok(())
}

/// Calls `visit(before, token, name)` for every `{{name}}` and returns the text after the last one.
fn scan<'a>(text: &'a str, mut visit: impl FnMut(&'a str, &'a str, &'a str)) -> &'a str {
    let mut rest = text;
    let mut from = 0;
    while let Some(close) = rest[from..].find("}}").map(|at| from + at) {
        let end = close + 2;
        // The nearest `{{` before the `}}`, so stray braces earlier on stay plain text.
        match rest[from..close].rfind("{{").map(|at| from + at) {
            Some(open) if is_variable_name(rest[open + 2..close].trim()) => {
                visit(&rest[..open], &rest[open..end], rest[open + 2..close].trim());
                rest = &rest[end..];
                from = 0;
            }
            _ => from = end,
        }
    }
    rest
}

/// Every `{{name}}` of `text` as (byte range of the whole token, trimmed name), in order.
pub fn tokens(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    scan(text, |_, token, name| {
        // `token` is a slice of `text`, so its offset is the difference of the pointers.
        let start = token.as_ptr() as usize - text.as_ptr() as usize;
        found.push((start..start + token.len(), name));
    });
    found
}

/// Replaces known variables (spaces inside the braces are ignored); unknown ones stay as written.
pub fn substitute(text: &str, vars: &VarMap) -> String {
    let mut out = String::with_capacity(text.len());
    let tail = scan(text, |before, token, name| {
        out.push_str(before);
        out.push_str(vars.get(name).map_or(token, String::as_str));
    });
    out.push_str(tail);
    out
}

/// Names used in `text` that `vars` lacks, each once, in order of appearance.
pub fn unresolved(text: &str, vars: &VarMap) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    scan(text, |_, _, name| {
        if !vars.contains_key(name) && !missing.iter().any(|seen| seen == name) {
            missing.push(name.to_string());
        }
    });
    missing
}
