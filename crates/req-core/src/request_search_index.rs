//! The in-memory index behind quick open: every request's name, folder path, method and URL,
//! prepared once (off the UI thread) and searched on each keystroke.

use crate::fuzzy_match::{Haystack, merge_ranges, query_words};
use crate::item_path::ItemPath;
use crate::workspace_store::{Workspace, read_request_file};
use std::ops::Range;

/// A match in the name counts more than the same match in the path, which beats the URL.
const NAME_BONUS: i32 = 300;
const URL_PENALTY: i32 = 300;
const METHOD_SCORE: i32 = 500;

pub struct IndexedRequest {
    pub path: ItemPath,
    pub method: String,
    pub url: String,
    name_hay: Haystack,
    path_hay: Haystack,
    url_hay: Haystack,
}

impl IndexedRequest {
    pub fn new(path: ItemPath, method: impl Into<String>, url: impl Into<String>) -> Self {
        let url = url.into();
        Self { name_hay: Haystack::new(path.name()), path_hay: Haystack::new(path.as_str()), url_hay: Haystack::new(&url), method: method.into(), url, path }
    }

    pub fn name(&self) -> &str {
        self.path.name()
    }

    /// The folders above the request, "" at the root.
    pub fn folder(&self) -> &str {
        let path = self.path.as_str();
        path.rfind('/').map_or("", |at| &path[..at])
    }
}

/// One result: which entry, how good, and what to highlight in each shown text.
#[derive(Debug)]
pub struct IndexHit {
    pub entry: usize,
    pub score: i32,
    pub name: Vec<Range<usize>>,
    pub folder: Vec<Range<usize>>,
    pub url: Vec<Range<usize>>,
}

#[derive(Default)]
pub struct RequestIndex {
    pub entries: Vec<IndexedRequest>,
}

impl RequestIndex {
    /// Reads every request of the workspace; an unreadable file is listed with method "?".
    pub fn build(ws: &Workspace) -> anyhow::Result<Self> {
        let entries = ws
            .request_paths()?
            .into_iter()
            .map(|path| match ws.request_file(&path).and_then(|file| read_request_file(&file)) {
                Ok(doc) => IndexedRequest::new(path, doc.method, doc.url),
                Err(_) => IndexedRequest::new(path, "?", ""),
            })
            .collect();
        Ok(Self { entries })
    }

    /// Best first, at most `limit`. `method` keeps only methods starting with it. With an empty
    /// query the `recent` paths (newest first) lead, then the rest in tree order.
    pub fn search(&self, query: &str, method: Option<&str>, recent: &[String], limit: usize) -> Vec<IndexHit> {
        let words = query_words(query);
        let method = method.map(str::to_ascii_uppercase);
        let ranks: std::collections::HashMap<&str, usize> = recent.iter().enumerate().map(|(rank, path)| (path.as_str(), rank)).collect();
        let mut hits: Vec<IndexHit> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| method.as_ref().is_none_or(|m| e.method.starts_with(m.as_str())))
            .filter_map(|(index, entry)| {
                let mut hit = match_entry(entry, &words)?;
                hit.entry = index;
                if let Some(rank) = ranks.get(entry.path.as_str()) {
                    // Decides between equals only when typing; leads the list when not.
                    let weight = recent.len() - rank;
                    hit.score += if words.is_empty() { 1_000 + weight as i32 } else { weight.min(50) as i32 };
                }
                Some(hit)
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.entry.cmp(&b.entry)));
        hits.truncate(limit);
        for hit in &mut hits {
            hit.name = merge_ranges(std::mem::take(&mut hit.name));
            hit.folder = merge_ranges(std::mem::take(&mut hit.folder));
            hit.url = merge_ranges(std::mem::take(&mut hit.url));
        }
        hits
    }
}

/// Every word must match somewhere; each takes its best field.
fn match_entry(entry: &IndexedRequest, words: &[Vec<char>]) -> Option<IndexHit> {
    let mut hit = IndexHit { entry: 0, score: 0, name: Vec::new(), folder: Vec::new(), url: Vec::new() };
    for word in words {
        let name = entry.name_hay.find(word).map(|m| (m.score + NAME_BONUS, m.positions));
        let path = entry.path_hay.find(word).map(|m| (m.score, m.positions));
        let url = entry.url_hay.find(word).map(|m| (m.score - URL_PENALTY, m.positions));
        let is_method = entry.method.chars().count() >= word.len() && entry.method.chars().zip(word).all(|(c, w)| c.to_ascii_lowercase() == *w);
        let method = is_method.then_some(METHOD_SCORE + word.len() as i32);
        let best = [&name, &path, &url].into_iter().flatten().map(|(score, _)| *score).chain(method).max()?;
        hit.score += best;
        if name.as_ref().is_some_and(|(score, _)| *score == best) {
            hit.name.extend(entry.name_hay.byte_ranges(&name?.1));
        } else if path.as_ref().is_some_and(|(score, _)| *score == best) {
            split_path_ranges(entry, entry.path_hay.byte_ranges(&path?.1), &mut hit);
        } else if url.as_ref().is_some_and(|(score, _)| *score == best) {
            hit.url.extend(entry.url_hay.byte_ranges(&url?.1));
        }
    }
    Some(hit)
}

/// Ranges in the full path, shared out between the folder text and the name text.
fn split_path_ranges(entry: &IndexedRequest, ranges: Vec<Range<usize>>, hit: &mut IndexHit) {
    let folder = entry.folder().len();
    let name_at = entry.path.as_str().len() - entry.name().len();
    for range in ranges {
        if range.start < folder {
            hit.folder.push(range.start..range.end.min(folder));
        }
        if range.end > name_at {
            hit.name.push(range.start.max(name_at) - name_at..range.end - name_at);
        }
    }
}
