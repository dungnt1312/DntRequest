//! One-time import of the v0.1 send history (`history.jsonl` in the app data folder) into the
//! request log, after which the file is removed. Only the request line and the outcome are kept,
//! masked with every known secret: the old entries could hold values typed into a request. They name no project, and
//! which one was open then is unknown, so their rows have none.

use crate::app_paths::write_file_atomic;
use crate::captured_values::mask_kept;
use crate::environment_migration::add_unmoved_secrets;
use crate::request_log_record::LogRecord;
use crate::request_log_store::RequestLog;
use crate::request_model::RequestDoc;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::io::ErrorKind;
use std::path::Path;

const HISTORY_FILE: &str = "history.jsonl";

#[derive(Deserialize)]
struct Entry {
    at_unix_ms: u64,
    doc: RequestDoc,
    #[serde(default)]
    source_path: Option<String>,
    #[serde(default)]
    status: Option<u16>,
    #[serde(default)]
    elapsed_ms: u64,
    #[serde(default)]
    error: Option<String>,
}

fn record(entry: Entry, mask: &SecretSet) -> LogRecord {
    let outcome = match (entry.status, &entry.error) {
        (Some(status), _) if status >= 400 => "http_error",
        (Some(_), _) => "ok",
        (None, Some(error)) if error.starts_with("Denied") => "denied",
        _ => "network_error",
    };
    let url = mask.mask(&entry.doc.url);
    let host = url.split("://").nth(1).and_then(|rest| rest.split(['/', '?']).next()).unwrap_or_default().to_string();
    let collection = entry.source_path.as_deref().and_then(|p| p.split_once('/')).map(|(c, _)| c.to_string());
    LogRecord {
        at_ms: entry.at_unix_ms,
        caller: "user".into(),
        caller_detail: Some("imported history".into()),
        collection,
        item_path: entry.source_path,
        method: mask.mask(&entry.doc.method),
        url,
        host,
        status: entry.status,
        outcome: outcome.into(),
        error: entry.error.map(|e| mask.mask(&e)),
        duration_ms: entry.elapsed_ms,
        ..LogRecord::default()
    }
}

/// Returns how many entries were imported. A missing file means there is nothing to do.
pub fn import_history(data_dir: &Path, workspace: Option<&Workspace>, log: &RequestLog) -> Result<usize> {
    let file = data_dir.join(HISTORY_FILE);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error).context("couldn't read the old history"),
    };
    let mut mask = SecretSet::default();
    if let Some(ws) = workspace {
        add_unmoved_secrets(ws, &mut mask)?;
        for collection in crate::dashboard_panel_store::collections(ws)? {
            TrustedCollection::open(ws, &collection)?.add_all_secrets(&mut mask);
        }
        mask_kept(ws, &mut mask);
    }
    let entries: Vec<Entry> = String::from_utf8_lossy(&bytes).lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let count = entries.len();
    let dropped = log.dropped();
    for entry in entries {
        log.append(record(entry, &mask));
    }
    log.flush();
    // Entries that were not written stay in the file for the next start.
    if log.dropped() != dropped {
        anyhow::bail!("the request log couldn't take the old history");
    }
    // Emptied first, so a file that can't be removed is not imported twice.
    write_file_atomic(&file, b"").context("couldn't clear the old history")?;
    std::fs::remove_file(&file).context("couldn't remove the old history")?;
    Ok(count)
}
