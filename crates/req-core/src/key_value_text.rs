//! A params / headers / form table as text: the "bulk edit" format (`key: value` per line, `#` in
//! front = row switched off) and what a pasted block means (header lines, `a=1&b=2`, two columns).

use crate::request_model::KeyValue;
use crate::url_query_codec::decode_pairs;

/// One `key: value` line per row; empty rows are left out. Descriptions are not part of the text.
pub fn format_bulk(rows: &[KeyValue]) -> String {
    rows.iter()
        .filter(|row| !row.key.is_empty() || !row.value.is_empty())
        .map(|row| format!("{}{}: {}", if row.enabled { "" } else { "# " }, row.key, row.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Splits at the first `:` after the first character, so a pseudo header like `:path` survives.
fn split_colon(line: &str) -> Option<(&str, &str)> {
    let at = line.char_indices().skip(1).find(|(_, c)| *c == ':')?.0;
    Some((&line[..at], &line[at + 1..]))
}

fn parse_line(line: &str) -> Option<KeyValue> {
    let (enabled, line) = match line.trim().strip_prefix('#') {
        Some(rest) => (false, rest.trim_start()),
        None => (true, line.trim()),
    };
    if line.is_empty() {
        return None;
    }
    // A tab wins: two columns copied from a spreadsheet may hold colons.
    let (key, value) = line.split_once('\t').or_else(|| split_colon(line)).unwrap_or((line, ""));
    Some(KeyValue { enabled, ..KeyValue::new(key.trim(), value.trim()) })
}

pub fn parse_bulk(text: &str) -> Vec<KeyValue> {
    text.lines().filter_map(parse_line).collect()
}

/// Rows meant by a pasted text, or `None` when it is just a value for one cell.
pub fn parse_pasted(text: &str) -> Option<Vec<KeyValue>> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    match lines.as_slice() {
        [] => None,
        [line] => {
            let line = line.trim();
            // A query string: several `key=value` parts and nothing a URL or a sentence would have.
            let query = line.strip_prefix('?').unwrap_or(line);
            let is_query = query.contains('&') && !query.contains([' ', '/', '?']) && query.split('&').all(|p| p.contains('='));
            if is_query {
                return decode_pairs(query);
            }
            line.contains('\t').then(|| parse_bulk(line))
        }
        _ => {
            let header_like = |line: &&str| line.contains('\t') || split_colon(line.trim()).is_some_and(|(k, _)| !k.trim().contains(' '));
            if lines.iter().all(header_like) {
                return Some(lines.iter().filter_map(|l| parse_line(l)).collect());
            }
            lines
                .iter()
                .all(|l| l.contains('='))
                .then(|| lines.iter().filter_map(|l| l.trim().split_once('=').map(|(k, v)| KeyValue::new(k.trim(), v.trim()))).collect())
        }
    }
}

/// Bulk text has no descriptions: each new row takes the one of the old row with the same key
/// (the n-th of equal keys gets the n-th).
pub fn keep_descriptions(old: &[KeyValue], new: &mut [KeyValue]) {
    let mut used = vec![false; old.len()];
    for row in new {
        if let Some(at) = (0..old.len()).find(|&i| !used[i] && old[i].key == row.key) {
            used[at] = true;
            row.description = old[at].description.clone();
        }
    }
}
