//! JSON flattened into rows (document order) for the Tree view: each row knows where its subtree
//! ends, so listing the visible rows skips folded ones without walking them.

use crate::json_path_filter::{key_path, parse};
use serde_json::Value;
use std::collections::HashSet;

/// Rows built at most; a document with more is cut and says so.
pub const MAX_TREE_NODES: usize = 500_000;
/// "Expand all" opens levels only while this many rows stay visible.
pub const EXPAND_ALL_LIMIT: usize = 20_000;
const SUMMARY_CHARS: usize = 200;
const NO_PARENT: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonKind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

impl JsonKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Object => "object",
            Self::Array => "array",
            Self::String => "string",
            Self::Number => "number",
            Self::Bool => "bool",
            Self::Null => "null",
        }
    }

    pub fn is_container(self) -> bool {
        matches!(self, Self::Object | Self::Array)
    }
}

enum Step {
    /// A top row: its whole JSONPath.
    Root(String),
    Key(String),
    Index(usize),
}

pub struct TreeRow {
    pub depth: u16,
    pub kind: JsonKind,
    /// The value, or the number of items of a container.
    pub summary: String,
    step: Step,
    parent: u32,
    /// Index after the last row of this subtree.
    end: u32,
}

impl TreeRow {
    pub fn key(&self) -> String {
        match &self.step {
            Step::Root(path) => path.clone(),
            Step::Key(key) => key.clone(),
            Step::Index(index) => format!("[{index}]"),
        }
    }

    pub fn has_children(&self, index: usize) -> bool {
        self.end as usize > index + 1
    }
}

#[derive(Default)]
pub struct JsonTree {
    pub rows: Vec<TreeRow>,
    pub truncated: bool,
}

impl JsonTree {
    /// `roots` are (JSONPath, value): `("$", document)` or the matches of a filter.
    pub fn build<'a>(roots: impl IntoIterator<Item = (String, &'a Value)>) -> Self {
        let mut tree = Self::default();
        for (path, value) in roots {
            tree.add(value, Step::Root(path), 0, NO_PARENT);
        }
        tree
    }

    // Recursion is bounded: serde_json refuses documents nested deeper than 128.
    fn add(&mut self, value: &Value, step: Step, depth: u16, parent: u32) {
        if self.rows.len() >= MAX_TREE_NODES {
            self.truncated = true;
            return;
        }
        let (kind, summary) = match value {
            Value::Object(map) => (JsonKind::Object, format!("{{{}}}", map.len())),
            Value::Array(list) => (JsonKind::Array, format!("[{}]", list.len())),
            Value::String(text) => (JsonKind::String, short(text)),
            Value::Number(number) => (JsonKind::Number, number.to_string()),
            Value::Bool(flag) => (JsonKind::Bool, flag.to_string()),
            Value::Null => (JsonKind::Null, "null".to_string()),
        };
        let index = self.rows.len() as u32;
        self.rows.push(TreeRow { depth, kind, summary, step, parent, end: index + 1 });
        match value {
            Value::Object(map) => map.iter().for_each(|(key, child)| self.add(child, Step::Key(key.clone()), depth + 1, index)),
            Value::Array(list) => list.iter().enumerate().for_each(|(i, child)| self.add(child, Step::Index(i), depth + 1, index)),
            _ => {}
        }
        self.rows[index as usize].end = self.rows.len() as u32;
    }

    /// Normalized JSONPath of a row, the form `select_with_paths` gives.
    pub fn path(&self, index: usize) -> String {
        let mut steps = Vec::new();
        let mut at = index as u32;
        while at != NO_PARENT {
            let row = &self.rows[at as usize];
            steps.push(&row.step);
            at = row.parent;
        }
        steps.iter().rev().fold(String::new(), |path, step| match step {
            Step::Root(root) => root.clone(),
            Step::Key(key) => key_path(&path, key),
            Step::Index(i) => format!("{path}[{i}]"),
        })
    }

    /// Row numbers to show. `keep` (from a text filter) hides the rest.
    pub fn visible(&self, expanded: &HashSet<u32>, keep: Option<&[bool]>) -> Vec<u32> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < self.rows.len() {
            if keep.is_some_and(|keep| !keep[at]) {
                at = self.rows[at].end as usize;
                continue;
            }
            out.push(at as u32);
            // A filtered tree is shown open: its matches are what was asked for.
            at = if keep.is_some() || expanded.contains(&(at as u32)) { at + 1 } else { self.rows[at].end as usize };
        }
        out
    }

    /// Containers down to `depth` levels.
    pub fn expanded_to(&self, depth: u16) -> HashSet<u32> {
        self.rows.iter().enumerate().filter(|(_, r)| r.kind.is_container() && r.depth < depth).map(|(i, _)| i as u32).collect()
    }

    /// Opens level by level while the list stays under [`EXPAND_ALL_LIMIT`]; the flag says
    /// whether everything is open.
    pub fn expand_all(&self) -> (HashSet<u32>, bool) {
        let deepest = self.rows.iter().map(|r| r.depth).max().unwrap_or(0);
        let mut per_level = vec![0usize; deepest as usize + 1];
        self.rows.iter().for_each(|r| per_level[r.depth as usize] += 1);
        let (mut levels, mut shown) = (0u16, per_level.first().copied().unwrap_or(0));
        while levels < deepest && shown + per_level[levels as usize + 1] <= EXPAND_ALL_LIMIT {
            levels += 1;
            shown += per_level[levels as usize];
        }
        (self.expanded_to(levels), levels == deepest)
    }

    /// Rows whose key or value contains `needle` (lower case), with their ancestors and children.
    pub fn matching(&self, needle: &str) -> (Vec<bool>, usize) {
        let mut keep = vec![false; self.rows.len()];
        let mut matches = 0;
        let mut inside = 0;
        for (index, row) in self.rows.iter().enumerate() {
            let value_hit = !row.kind.is_container() && row.summary.to_lowercase().contains(needle);
            if value_hit || row.key().to_lowercase().contains(needle) {
                matches += 1;
                inside = inside.max(row.end as usize);
                let mut at = index as u32;
                while at != NO_PARENT && !keep[at as usize] {
                    keep[at as usize] = true;
                    at = self.rows[at as usize].parent;
                }
            }
            if index < inside {
                keep[index] = true;
            }
        }
        (keep, matches)
    }
}

fn short(text: &str) -> String {
    let mut out: String = text.chars().take(SUMMARY_CHARS).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if text.chars().nth(SUMMARY_CHARS).is_some() {
        out.push('…');
    }
    format!("\"{out}\"")
}

/// The value at a path of [`JsonTree::path`], as text to copy: a string without quotes.
pub fn value_text(document: &Value, path: &str) -> Option<String> {
    let parsed = parse(path).ok()?;
    let value = *parsed.select(document).first()?;
    match value {
        Value::String(text) => Some(text.clone()),
        other => serde_json::to_string_pretty(other).ok(),
    }
}
