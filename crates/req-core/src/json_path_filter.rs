//! A small JSONPath subset over `serde_json::Value`, for filtering responses and picking values:
//! `$`, `.key`, `['key']`, `[index]` (negative counts from the end), `[*]`, `.*`, `..key`
//! (recursive descent) and slices `[a:b]`. A node is reported once, even when several `..`
//! segments could reach it twice; this also bounds the work to one visit per node and segment.

use crate::json_path_parser::parse_segments;
use anyhow::Result;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Selector {
    Key(String),
    Index(i64),
    Slice(Option<i64>, Option<i64>),
    Wildcard,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Segment {
    pub recursive: bool,
    pub selector: Selector,
}

/// A parsed path, reusable on any number of documents.
#[derive(Clone, Debug, PartialEq)]
pub struct JsonPath {
    segments: Vec<Segment>,
}

pub fn parse(path: &str) -> Result<JsonPath> {
    Ok(JsonPath { segments: parse_segments(path)? })
}

/// A matched node with its path; the path stays empty when nobody asked for it.
type Match<'a> = (String, &'a Value);

impl JsonPath {
    pub fn select<'a>(&self, root: &'a Value) -> Vec<&'a Value> {
        self.walk(root, false).into_iter().map(|(_, value)| value).collect()
    }

    /// Each match with its normalized path (`$.data[0]['odd key']`), which `parse` accepts.
    pub fn select_with_paths<'a>(&self, root: &'a Value) -> Vec<(String, &'a Value)> {
        self.walk(root, true)
    }

    fn walk<'a>(&self, root: &'a Value, track: bool) -> Vec<Match<'a>> {
        let mut current = vec![(if track { "$".to_string() } else { String::new() }, root)];
        for segment in &self.segments {
            if segment.recursive {
                current = with_descendants(current, track);
            }
            let mut next = Vec::new();
            for (path, value) in &current {
                apply(&segment.selector, path, value, track, &mut next);
            }
            current = next;
        }
        current
    }
}

pub(crate) fn key_path(parent: &str, key: &str) -> String {
    let mut chars = key.chars();
    let plain = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_') && chars.all(|c| c.is_alphanumeric() || c == '_');
    if plain {
        format!("{parent}.{key}")
    } else {
        format!("{parent}['{}']", key.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

fn keyed<'a>(path: &str, key: &str, value: &'a Value, track: bool) -> Match<'a> {
    (if track { key_path(path, key) } else { String::new() }, value)
}

fn indexed<'a>(path: &str, index: usize, value: &'a Value, track: bool) -> Match<'a> {
    (if track { format!("{path}[{index}]") } else { String::new() }, value)
}

fn children<'a>(path: &str, value: &'a Value, track: bool) -> Vec<Match<'a>> {
    match value {
        Value::Object(map) => map.iter().map(|(key, child)| keyed(path, key, child, track)).collect(),
        Value::Array(list) => list.iter().enumerate().map(|(i, child)| indexed(path, i, child, track)).collect(),
        _ => Vec::new(),
    }
}

/// Every node and everything below it, in document order. A stack, not recursion: depth is data.
fn with_descendants(roots: Vec<Match<'_>>, track: bool) -> Vec<Match<'_>> {
    let mut seen: HashSet<*const Value> = HashSet::new();
    let mut all = Vec::new();
    let mut stack: Vec<Match<'_>> = roots.into_iter().rev().collect();
    while let Some((path, value)) = stack.pop() {
        if seen.insert(std::ptr::from_ref(value)) {
            stack.extend(children(&path, value, track).into_iter().rev());
            all.push((path, value));
        }
    }
    all
}

/// Position in an array of `len` for a possibly negative index, clamped to `0..=len`.
fn bound(index: i64, len: usize) -> usize {
    let len = len as i64;
    let position = if index < 0 { index.saturating_add(len) } else { index };
    position.clamp(0, len) as usize
}

fn apply<'a>(selector: &Selector, path: &str, value: &'a Value, track: bool, out: &mut Vec<Match<'a>>) {
    match (selector, value) {
        (Selector::Wildcard, _) => out.extend(children(path, value, track)),
        (Selector::Key(key), Value::Object(map)) => out.extend(map.get(key).map(|child| keyed(path, key, child, track))),
        (Selector::Index(index), Value::Array(list)) => {
            let position = if *index < 0 { index.saturating_add(list.len() as i64) } else { *index };
            let found = usize::try_from(position).ok().and_then(|i| list.get(i).map(|child| indexed(path, i, child, track)));
            out.extend(found);
        }
        (Selector::Slice(start, end), Value::Array(list)) => {
            let from = start.map_or(0, |i| bound(i, list.len()));
            let to = end.map_or(list.len(), |i| bound(i, list.len()));
            out.extend((from..to).map(|i| indexed(path, i, &list[i], track)));
        }
        _ => {}
    }
}
