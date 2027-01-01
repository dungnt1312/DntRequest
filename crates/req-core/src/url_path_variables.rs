//! Path variables in Postman's style: in `{{base}}/users/:id` the segment `:id` stands for a row of
//! `RequestDoc::path_variables`. Only a whole segment of the path counts, never the host, a port, the query or the
//! fragment, and never what the value of a `{{variable}}` brings along. The names come from the URL alone: the table of a
//! request follows it. The address of a WebSocket has none.

use crate::request_model::{KeyValue, RequestDoc};
use crate::url_query_codec::encode_component;
use anyhow::{Result, ensure};
use std::ops::Range;

/// A stretch of a URL, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UrlPart<'a> {
    Text(&'a str),
    /// `:name`, and what the table says about it.
    Variable { name: &'a str, row: Option<&'a KeyValue> },
}

/// Where the names stand in `url`, without their colon.
fn names_in(url: &str) -> Vec<Range<usize>> {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    // Behind the scheme comes the host, not a segment.
    let start = url[..end].find("://").map_or(0, |at| at + 3);
    let mut found = Vec::new();
    let mut slash = url[start..end].find('/').map(|at| start + at);
    while let Some(at) = slash {
        let next = url[at + 1..end].find('/').map(|length| at + 1 + length);
        let segment = at + 1..next.unwrap_or(end);
        let name = segment.start + 1..segment.end;
        // Braces belong to a `{{variable}}`, which is filled in on its own.
        if url[segment].starts_with(':') && !name.is_empty() && !url[name.clone()].contains(['{', '}']) {
            found.push(name);
        }
        slash = next;
    }
    found
}

/// The path variables of `url`, each once, in order.
pub fn path_variable_names(url: &str) -> Vec<&str> {
    let mut names = Vec::new();
    for at in names_in(url) {
        if !names.contains(&&url[at.clone()]) {
            names.push(&url[at]);
        }
    }
    names
}

/// One row for each path variable of `url`, with the value and description `rows` has for it.
pub fn path_variable_rows(url: &str, rows: &[KeyValue]) -> Vec<KeyValue> {
    let row = |name: &str| rows.iter().find(|row| row.key == name).cloned().unwrap_or_else(|| KeyValue::new(name, ""));
    path_variable_names(url).into_iter().map(|name| KeyValue { enabled: true, ..row(name) }).collect()
}

/// While a URL is edited: for each of `names` the place in `old` whose row it takes over. One that was renamed
/// (`:i` on the way to `:id`) keeps the row that stood in its place.
pub fn carried_over(names: &[&str], old: &[String]) -> Vec<Option<usize>> {
    let renamed = |at: usize| old.get(at).filter(|name| !names.contains(&name.as_str())).map(|_| at);
    names.iter().enumerate().map(|(at, name)| old.iter().position(|known| known == name).or_else(|| renamed(at))).collect()
}

pub(crate) fn url_parts<'a>(url: &'a str, rows: &'a [KeyValue]) -> Vec<UrlPart<'a>> {
    let (mut parts, mut done) = (Vec::new(), 0);
    for at in names_in(url) {
        let name = &url[at.clone()];
        parts.extend([UrlPart::Text(&url[done..at.start - 1]), UrlPart::Variable { name, row: rows.iter().find(|row| row.key == name) }]);
        done = at.end;
    }
    parts.push(UrlPart::Text(&url[done..]));
    parts
}

impl RequestDoc {
    pub(crate) fn url_parts(&self) -> Vec<UrlPart<'_>> {
        if self.settings.websocket { vec![UrlPart::Text(&self.url)] } else { url_parts(&self.url, &self.path_variables) }
    }

    /// The URL as written, cut up, with the values of its path variables as written in their place. One without a
    /// value stays `:name`.
    pub(crate) fn url_with_path_values(&self) -> Vec<&str> {
        let texts = |part| match part {
            UrlPart::Text(text) => ["", text],
            UrlPart::Variable { row: Some(row), .. } if !row.value.trim().is_empty() => ["", row.value.as_str()],
            UrlPart::Variable { name, .. } => [":", name],
        };
        self.url_parts().into_iter().flat_map(texts).filter(|text| !text.is_empty()).collect()
    }

    /// With the table that belongs to its URL.
    pub fn with_path_variables_of_url(mut self) -> Self {
        self.path_variables = path_variable_rows(&self.url, &self.path_variables);
        self
    }
}

/// The URL to send, and the same with something fixed in place of each value (`None` = it has no path variables): both
/// must go to the same server.
pub(crate) fn filled_url(doc: &RequestDoc, mut fill: impl FnMut(&str) -> String) -> Result<(String, Option<String>)> {
    let (mut url, mut probe, mut empty) = (String::new(), String::new(), Vec::new());
    let parts = doc.url_parts();
    for part in &parts {
        match part {
            UrlPart::Text(text) => {
                let text = fill(text);
                url.push_str(&text);
                probe.push_str(&text);
            }
            UrlPart::Variable { name, row } => {
                let value = row.map(|row| fill(&row.value)).unwrap_or_default();
                if value.trim().is_empty() && !empty.contains(name) {
                    empty.push(name);
                }
                // The URL parser would take them, also encoded, for "this folder" and "one up".
                ensure!(value != "." && value != "..", "the path variable :{name} cannot be \".\" or \"..\", which would change the path around it");
                url.push_str(&encode_component(&value));
                probe.push('x');
            }
        }
    }
    let names = empty.iter().map(|name| format!(":{name}")).collect::<Vec<_>>().join(", ");
    ensure!(empty.is_empty(), "no value for the path variable{} {names}: fill it in under Params, Path variables (`path_variables`)", if empty.len() == 1 { "" } else { "s" });
    Ok((url, (parts.len() > 1).then_some(probe)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_segment_of_the_path_is_a_path_variable() {
        let cases: [(&str, &[&str]); 17] = [
            ("{{base}}/users/:id/orders/:orderId", &["id", "orderId"]),
            ("/:id", &["id"]),
            ("https://api.test/:id?x=/:query#/:fragment", &["id"]),
            ("https://api.test/#/:fragment", &[]),
            ("https://api.test/a:b/items:batchGet", &[]),
            ("host:8080/x", &[]),
            ("http://host:8080/:id", &["id"]),
            ("http://:8080/x", &[]),
            (":8080/x", &[]),
            ("http://", &[]),
            ("http://a.test/:", &[]),
            ("http://a.test/:id/:id", &["id"]),
            ("http://a.test//:id/", &["id"]),
            ("http://a.test/:id.json", &["id.json"]),
            ("http://a.test/:{{name}}/{{a}}:b", &[]),
            ("http://a.test/x?next=http://b.test/:id", &[]),
            ("", &[]),
        ];
        for (url, wanted) in cases {
            assert_eq!(path_variable_names(url), wanted, "{url}");
        }
    }

    #[test]
    fn the_rows_follow_the_url() {
        let described = KeyValue { description: "the user".into(), ..KeyValue::new("id", "7") };
        let rows = [KeyValue::new("gone", "1"), KeyValue { enabled: false, ..described.clone() }];
        assert_eq!(path_variable_rows("/a/:new/:id", &rows), [KeyValue::new("new", ""), described], "a segment cannot be switched off");
        assert_eq!(path_variable_rows("/a", &rows), []);
    }

    #[test]
    fn a_value_stays_while_its_name_is_typed() {
        let old = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(carried_over(&["id", "order"], &old(&["i", "order"])), [Some(0), Some(1)]);
        assert_eq!(carried_over(&["order", "id"], &old(&["id", "order"])), [Some(1), Some(0)]);
        assert_eq!(carried_over(&["a", "new", "b"], &old(&["a", "b"])), [Some(0), None, Some(1)], "the row of :b is not taken by :new");
        assert_eq!(carried_over(&["a"], &old(&[])), [None]);
    }

    #[test]
    fn values_stand_in_the_url_as_written() {
        let doc = RequestDoc { url: "{{base}}/:a/:b/:c?d=:e".into(), path_variables: vec![KeyValue::new("a", "{{x}} y"), KeyValue::new("b", " ")], ..Default::default() };
        assert_eq!(doc.url_with_path_values().concat(), "{{base}}/{{x}} y/:b/:c?d=:e");
    }
}
