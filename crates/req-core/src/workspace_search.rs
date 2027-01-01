//! "Search in workspace": a text or regular expression looked up line by line in every request
//! file's name, URL, params, headers, auth fields, body and docs. Environment files are never
//! read, so secret variable values can be neither found nor shown.

use crate::fuzzy_match::merge_ranges;
use crate::item_path::ItemPath;
use crate::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use crate::workspace_store::{Workspace, read_request_file};
use anyhow::{Result, anyhow};
use regex::{Regex, RegexBuilder};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

/// The search stops here; the caller says the list is cut.
pub const MAX_HITS: usize = 1_000;
/// Characters of a line kept around its first match.
const SNIPPET_BEFORE: usize = 30;
const SNIPPET_CHARS: usize = 140;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchQuery {
    pub text: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchField {
    Name,
    Url,
    Param,
    Header,
    Auth,
    Body,
    Docs,
}

impl SearchField {
    pub fn label(self) -> &'static str {
        match self {
            SearchField::Name => "Name",
            SearchField::Url => "URL",
            SearchField::Param => "Param",
            SearchField::Header => "Header",
            SearchField::Auth => "Auth",
            SearchField::Body => "Body",
            SearchField::Docs => "Docs",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub path: ItemPath,
    pub method: String,
    pub field: SearchField,
    /// 1-based line inside the body or docs; 1 for single-line fields.
    pub line: usize,
    pub snippet: String,
    /// Byte ranges of the matches inside `snippet`.
    pub ranges: Vec<Range<usize>>,
}

pub(crate) struct Matcher {
    regex: Regex,
    whole_word: bool,
}

impl Matcher {
    pub fn new(query: &SearchQuery) -> Result<Self> {
        let pattern = if query.regex { query.text.clone() } else { regex::escape(&query.text) };
        let regex = RegexBuilder::new(&pattern).case_insensitive(!query.match_case).build().map_err(|error| {
            let text = error.to_string();
            // The last line of the parser's report says what is wrong.
            let reason = text.lines().last().unwrap_or("it cannot be read").trim_start_matches("error: ");
            anyhow!("Invalid regular expression: {reason}")
        })?;
        Ok(Self { regex, whole_word: query.whole_word })
    }

    pub fn matches(&self, line: &str) -> Vec<Range<usize>> {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        self.regex
            .find_iter(line)
            .map(|m| m.range())
            .filter(|r| !r.is_empty())
            .filter(|r| !self.whole_word || (!line[..r.start].chars().next_back().is_some_and(word) && !line[r.end..].chars().next().is_some_and(word)))
            .collect()
    }
}

/// The part of `line` shown in the results, with the match ranges moved along.
pub(crate) fn snippet(line: &str, ranges: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let first = ranges[0].start;
    let start = line[..first].char_indices().rev().nth(SNIPPET_BEFORE - 1).map_or(0, |(at, _)| at);
    let start = start + (line[start..first].len() - line[start..first].trim_start().len());
    let end = line[start..].char_indices().nth(SNIPPET_CHARS).map_or(line.len(), |(at, _)| start + at);
    let lead = if start > 0 { "\u{2026}" } else { "" };
    let kept = line[start..end].trim_end();
    // Matches on the whitespace trimmed away are not shown: a range must lie inside the text.
    let kept_end = start + kept.len();
    let text = format!("{lead}{kept}{}", if end < line.len() { "\u{2026}" } else { "" });
    let shown = ranges.iter().filter(|r| r.start >= start && r.start < kept_end).map(|r| r.start - start + lead.len()..r.end.min(kept_end) - start + lead.len());
    (text, merge_ranges(shown.collect()))
}

/// Every searched line of a request: (field, line number, text).
pub(crate) fn lines<'a>(path: &'a ItemPath, doc: &'a RequestDoc) -> Vec<(SearchField, usize, String)> {
    let pair = |field, kv: &'a KeyValue, separator: &str| (field, 1, format!("{}{separator}{}", kv.key, kv.value));
    let mut out = vec![(SearchField::Name, 1, path.name().to_string()), (SearchField::Url, 1, doc.url.clone())];
    out.extend(doc.path_variables.iter().chain(&doc.params).map(|kv| pair(SearchField::Param, kv, "=")));
    out.extend(doc.headers.iter().map(|kv| pair(SearchField::Header, kv, ": ")));
    match &doc.auth {
        AuthConfig::None | AuthConfig::Inherit => {}
        AuthConfig::Bearer { token } => out.push((SearchField::Auth, 1, format!("Bearer {token}"))),
        AuthConfig::Basic { username, password } => out.extend([(SearchField::Auth, 1, format!("username: {username}")), (SearchField::Auth, 1, format!("password: {password}"))]),
        AuthConfig::Oauth2 => out.push((SearchField::Auth, 1, "OAuth 2.0".into())),
        AuthConfig::ApiKey { key, value, .. } => out.push((SearchField::Auth, 1, format!("{key}: {value}"))),
    }
    let numbered = |field, text: &'a str| text.lines().enumerate().map(move |(at, line)| (field, at + 1, line.to_string()));
    match &doc.body {
        RequestBody::None => {}
        RequestBody::Raw { text, .. } => out.extend(numbered(SearchField::Body, text)),
        RequestBody::Form { fields } => out.extend(fields.iter().map(|kv| pair(SearchField::Body, kv, "="))),
        RequestBody::Multipart { parts } => out.extend(parts.iter().map(|p| (SearchField::Body, 1, format!("{}={}", p.key, p.value)))),
        RequestBody::Binary { path, .. } => out.push((SearchField::Body, 1, path.clone())),
        RequestBody::Graphql { query, variables, .. } => out.extend(numbered(SearchField::Body, query).chain(numbered(SearchField::Body, variables))),
    }
    out.extend(numbered(SearchField::Docs, &doc.docs));
    out
}

pub fn search_workspace(ws: &Workspace, query: &SearchQuery) -> Result<Vec<SearchHit>> {
    search_workspace_cancellable(ws, query, &AtomicBool::new(false))
}

/// Like `search_workspace`; gives up (with what it has) once `cancel` is set.
pub fn search_workspace_cancellable(ws: &Workspace, query: &SearchQuery, cancel: &AtomicBool) -> Result<Vec<SearchHit>> {
    let mut hits = Vec::new();
    if query.text.is_empty() {
        return Ok(hits);
    }
    let matcher = Matcher::new(query)?;
    for path in ws.request_paths()? {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // A file that cannot be read has nothing to show.
        let Ok(doc) = ws.request_file(&path).and_then(|file| read_request_file(&file)) else { continue };
        for (field, line, text) in lines(&path, &doc) {
            let ranges = matcher.matches(&text);
            if ranges.is_empty() {
                continue;
            }
            let (snippet, ranges) = snippet(&text, &ranges);
            hits.push(SearchHit { path: path.clone(), method: doc.method.clone(), field, line, snippet, ranges });
            if hits.len() >= MAX_HITS {
                return Ok(hits);
            }
        }
    }
    Ok(hits)
}
