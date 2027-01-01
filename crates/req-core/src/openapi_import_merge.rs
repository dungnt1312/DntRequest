//! Three-way merge of one imported request: `old` is what the last import made, `new` what the
//! file says now, `mine` the request on disk. What the file did not change stays as the user left
//! it; what it did change is taken over, naming the edits this replaces.

use crate::request_model::{KeyValue, RequestDoc};

pub(crate) struct Merged {
    pub doc: RequestDoc,
    /// One line per change, for the preview.
    pub details: Vec<String>,
}

fn field<T: PartialEq + Clone>(name: &str, old: &T, new: &T, mine: &T, details: &mut Vec<String>) -> T {
    if old == new || mine == new {
        return mine.clone();
    }
    details.push(if mine == old { format!("{name} changed") } else { format!("{name} changed; your edit is replaced") });
    new.clone()
}

/// Row by row: a value the user filled in is kept as long as the parameter exists.
fn rows(what: &str, old: &[KeyValue], new: &[KeyValue], mine: &[KeyValue], details: &mut Vec<String>) -> Vec<KeyValue> {
    let find = |rows: &[KeyValue], key: &str| rows.iter().find(|r| r.key == key).cloned();
    let mut out: Vec<KeyValue> = Vec::new();
    for row in mine {
        match (find(old, &row.key), find(new, &row.key)) {
            (Some(before), None) => {
                if *row == before {
                    details.push(format!("{what} {} removed", row.key));
                } else {
                    details.push(format!("{what} {} is gone from the API; your edited row stays", row.key));
                    out.push(row.clone());
                }
            }
            (Some(before), Some(now)) => {
                let value = if row.value == before.value { now.value.clone() } else { row.value.clone() };
                let enabled = if row.enabled == before.enabled { now.enabled } else { row.enabled };
                let description = if row.description == before.description { now.description.clone() } else { row.description.clone() };
                let merged = KeyValue { key: row.key.clone(), value, enabled, description };
                if merged != *row {
                    details.push(format!("{what} {} changed", row.key));
                }
                out.push(merged);
            }
            _ => out.push(row.clone()),
        }
    }
    for row in new {
        // One the user deleted stays away.
        if find(old, &row.key).is_none() && find(mine, &row.key).is_none() {
            details.push(format!("{what} {} added", row.key));
            out.push(row.clone());
        }
    }
    out
}

pub(crate) fn merge(old: &RequestDoc, new: &RequestDoc, mine: &RequestDoc) -> Merged {
    let mut details = Vec::new();
    let doc = RequestDoc {
        method: field("Method", &old.method, &new.method, &mine.method, &mut details),
        url: field("URL", &old.url, &new.url, &mine.url, &mut details),
        params: rows("Parameter", &old.params, &new.params, &mine.params, &mut details),
        headers: rows("Header", &old.headers, &new.headers, &mine.headers, &mut details),
        body: field("Body", &old.body, &new.body, &mine.body, &mut details),
        auth: field("Auth", &old.auth, &new.auth, &mine.auth, &mut details),
        docs: field("Docs", &old.docs, &new.docs, &mine.docs, &mut details),
        ..mine.clone()
    };
    Merged { doc, details }
}
