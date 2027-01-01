//! Checking and formatting a JSON body that may hold `{{variables}}`. Formatting only moves
//! whitespace: key order, number spelling and variables stay as typed.

use crate::variable_substitution::tokens;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonProblem {
    /// Both count from 1.
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// `text` with each variable outside a string read as a number of the same length, so positions
/// in error messages still match. Inside a string the digit is harmless too.
fn without_variables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (range, _) in tokens(text) {
        out.push_str(&text[done..range.start]);
        out.push('1');
        out.extend(std::iter::repeat_n(' ', text[range.clone()].chars().count() - 1));
        done = range.end;
    }
    out.push_str(&text[done..]);
    out
}

/// An empty body is fine.
pub fn check_json(text: &str) -> Result<(), JsonProblem> {
    if text.trim().is_empty() {
        return Ok(());
    }
    serde_json::from_str::<serde::de::IgnoredAny>(&without_variables(text)).map(drop).map_err(|e| {
        let full = e.to_string();
        let message = full.rsplit_once(" at line ").map_or(full.clone(), |(m, _)| m.to_string());
        JsonProblem { line: e.line().max(1), column: e.column().max(1), message }
    })
}

/// Two-space indentation, one item per line.
pub fn format_json(text: &str) -> Result<String, JsonProblem> {
    check_json(text)?;
    let variables: Vec<_> = tokens(text).into_iter().map(|(range, _)| range).collect();
    let mut out = String::with_capacity(text.len() * 2);
    let (mut depth, mut in_string, mut escaped, mut skip_to) = (0usize, false, false, 0);
    // True right after `{` or `[`: a line break is owed unless the container closes at once.
    let mut opened = false;
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n(' ', depth * 2));
    };
    for (at, c) in text.char_indices() {
        if at < skip_to {
            continue;
        }
        if in_string {
            out.push(c);
            (in_string, escaped) = (escaped || c != '"', !escaped && c == '\\');
            continue;
        }
        if c.is_whitespace() {
            continue;
        }
        let closing = matches!(c, '}' | ']');
        let variable = variables.iter().find(|r| r.start == at);
        if opened && !(closing && variable.is_none()) {
            newline(&mut out, depth);
        }
        if let Some(range) = variable {
            out.push_str(&text[range.clone()]);
            (skip_to, opened) = (range.end, false);
            continue;
        }
        match c {
            '{' | '[' => {
                out.push(c);
                depth += 1;
                opened = true;
                continue;
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if !opened {
                    newline(&mut out, depth);
                }
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            '"' => {
                out.push(c);
                in_string = true;
            }
            _ => out.push(c),
        }
        opened = false;
    }
    Ok(out)
}
