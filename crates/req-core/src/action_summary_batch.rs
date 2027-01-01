//! Many requests written by one call, in the words of one question: how many, which existing ones change, where they go,
//! then each with method, name and URL as written, and what is new in it. Warnings of a single request stay warnings.

use crate::action_summary::{SummaryPlace, SummaryWriter, counted, name_list};
use crate::action_summary_changes::{color_text, parsed};
use crate::action_summary_request::describe_request;
use crate::action_summary_rows::without_password;
use crate::chat_change::Change;
use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::text_diff::DiffKind;
use crate::workspace_store::REQUEST_SUFFIX;
use std::collections::BTreeSet;

pub(crate) struct BatchRow {
    pub path: ItemPath,
    pub before: Option<RequestDoc>,
    pub after: RequestDoc,
}

fn row_of(change: &Change) -> Option<BatchRow> {
    let Change::File { rel, before, after } = change else { return None };
    Some(BatchRow { path: ItemPath::parse(rel.strip_suffix(REQUEST_SUFFIX)?).ok()?, before: parsed(before.as_ref()), after: parsed(after.as_ref())? })
}

/// Every request on a line of its own, then the parts of each.
pub(crate) fn describe_rows(w: &mut SummaryWriter, place: SummaryPlace, rows: &[BatchRow]) {
    let texts: Vec<_> = rows.iter().map(|row| (if row.before.is_some() { DiffKind::Same } else { DiffKind::Added }, format!("{} {}  {}{}", row.after.method, row.path, without_password(row.after.url.trim()), if row.before.is_some() { "  (exists, is changed)" } else { "" }))).collect();
    w.list("All requests", texts.iter().map(|(kind, text)| (*kind, text.as_str())));
    let mut hidden = Vec::new();
    for row in rows {
        let mut one = w.another();
        describe_request(&mut one, place, &row.path, row.before.as_ref(), &row.after);
        if !w.take_in(row.path.as_str(), one) {
            hidden.push(row.path.as_str());
        }
    }
    if !hidden.is_empty() {
        w.warn("Not shown", format!("what is in {}, too long to read here: {}", counted(hidden.len(), "request"), name_list(hidden)));
    }
}

pub(crate) fn describe_batch(w: &mut SummaryWriter, place: SummaryPlace, changes: &[Change]) {
    let rows: Vec<BatchRow> = changes.iter().filter_map(row_of).collect();
    let existing: Vec<&str> = rows.iter().filter(|row| row.before.is_some()).map(|row| row.path.as_str()).collect();
    if !rows.is_empty() {
        w.say("Writes", format!("{}: {} new, {} changed", counted(rows.len(), "request"), rows.len() - existing.len(), existing.len()));
    }
    if !existing.is_empty() {
        w.warn("Overwrites", format!("{}: {}", counted(existing.len(), "existing request"), name_list(existing)));
    }
    let folders: BTreeSet<&str> = changes.iter().filter_map(|change| if let Change::Folder { rel, implicit: false } = change { Some(rel.as_str()) } else { None }).collect();
    if !folders.is_empty() {
        w.say(if folders.len() == 1 { "New folder" } else { "New folders" }, name_list(folders));
    }
    let colors: Vec<String> = changes.iter().filter_map(|change| if let Change::Color { folder, before, after } = change { Some(color_text(folder, before.as_deref(), after.as_deref())) } else { None }).collect();
    if !colors.is_empty() {
        w.say("Colors", name_list(colors.iter().map(String::as_str)));
    }
    describe_rows(w, place, &rows);
}
