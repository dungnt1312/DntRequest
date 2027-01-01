//! Scheduled checks ("run every N minutes, expect status X"), one list per collection in
//! `<collection>/dashboards/checks.json`. Kept beside the panels rather than in the request file,
//! so neither the editor nor the item tools rewrite them.

use crate::app_paths::write_file_atomic;
use crate::dashboard_panel_store::{DASHBOARDS_DIR, collections};
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::schedule_approvals::forget_approval;
use crate::schedule_job::JobId;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::sync::{Mutex, PoisonError};

pub(crate) const CHECKS_FILE: &str = "checks.json";

static SAVE: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScheduledCheck {
    /// Saved request, `collection/folder/name`, or with `folder` the folder to run.
    pub request: String,
    /// Run every request of the folder (`collection_runner`) and expect all of them to pass.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
    #[serde(default)]
    pub environment: Option<String>,
    pub every_minutes: u32,
    #[serde(default = "ok_status")]
    pub expect_status: u16,
}

fn ok_status() -> u16 {
    200
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct CheckFile {
    checks: Vec<ScheduledCheck>,
}

fn read(ws: &Workspace, collection: &str) -> Result<Vec<ScheduledCheck>> {
    let file = ws.collection_dir(collection)?.join(DASHBOARDS_DIR).join(CHECKS_FILE);
    let context = || format!("cannot read the checks of {collection}");
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(context),
    };
    let parsed: CheckFile = serde_json::from_str(text.trim_start_matches('\u{feff}')).with_context(context)?;
    // A hand-edited entry that points outside its collection, or never waits, is not run.
    Ok(parsed
        .checks
        .into_iter()
        .filter(|check| check.every_minutes >= 1 && ItemPath::parse(&check.request).is_ok_and(|p| (check.folder || p.parent().is_some()) && same_name(p.collection(), collection)))
        .collect())
}

fn write(ws: &Workspace, collection: &str, checks: Vec<ScheduledCheck>) -> Result<()> {
    let dir = ws.collection_dir(collection)?.join(DASHBOARDS_DIR);
    let text = serde_json::to_string_pretty(&CheckFile { checks })?;
    std::fs::create_dir_all(&dir)
        .and_then(|()| write_file_atomic(&dir.join(CHECKS_FILE), text.as_bytes()))
        .with_context(|| format!("cannot save the checks of {collection}"))?;
    bump_change_counter();
    Ok(())
}

/// Every check of every collection. A damaged list is skipped.
pub fn list_checks(ws: &Workspace) -> Result<Vec<ScheduledCheck>> {
    Ok(collections(ws)?.iter().flat_map(|c| read(ws, c).unwrap_or_default()).collect())
}

pub fn find_check(ws: &Workspace, request: &ItemPath) -> Option<ScheduledCheck> {
    read(ws, request.collection()).ok()?.into_iter().find(|c| same_name(&c.request, request.as_str()))
}

/// The checks of the collection with `check` in place of the one of the same request.
fn with_check(ws: &Workspace, check: ScheduledCheck) -> Result<(ItemPath, Vec<ScheduledCheck>)> {
    let path = ItemPath::parse(&check.request)?;
    ensure!(check.folder || path.parent().is_some(), "only a request inside a collection can be checked");
    ensure!(check.every_minutes >= 1, "the interval must be at least 1 minute");
    ensure!((100..=599).contains(&check.expect_status), "the expected status must be between 100 and 599");
    let mut checks = read(ws, path.collection())?;
    checks.retain(|c| !same_name(&c.request, &check.request));
    checks.push(check);
    Ok((path, checks))
}

/// Adds the check, replacing the one of the same request.
pub fn save_check(ws: &Workspace, check: ScheduledCheck) -> Result<()> {
    let _guard = SAVE.lock().unwrap_or_else(PoisonError::into_inner);
    let (path, checks) = with_check(ws, check)?;
    write(ws, path.collection(), checks)
}

/// The list of checks of `collection`, relative to the workspace.
pub(crate) fn checks_rel(collection: &str) -> String {
    format!("{collection}/{DASHBOARDS_DIR}/{CHECKS_FILE}")
}

/// What `save_check` would write.
pub(crate) fn text_with_check(ws: &Workspace, check: ScheduledCheck) -> Result<String> {
    Ok(serde_json::to_string_pretty(&CheckFile { checks: with_check(ws, check)?.1 })?)
}

/// What `remove_check` would write.
pub(crate) fn text_without_check(ws: &Workspace, request: &ItemPath) -> Result<String> {
    let mut checks = read(ws, request.collection())?;
    checks.retain(|c| !same_name(&c.request, request.as_str()));
    Ok(serde_json::to_string_pretty(&CheckFile { checks })?)
}

/// The checks in the text of such a file; none when it cannot be read.
pub(crate) fn checks_of_text(text: &str) -> Vec<ScheduledCheck> {
    serde_json::from_str::<CheckFile>(text.trim_start_matches('\u{feff}')).map(|file| file.checks).unwrap_or_default()
}

/// The checks that name the environment `from` name `to`. They wait for the user then, like after any change.
pub(crate) fn rename_environment_in_checks(ws: &Workspace, collection: &str, from: &str, to: &str) -> Result<()> {
    let _guard = SAVE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut checks = read(ws, collection)?;
    for check in checks.iter_mut().filter(|check| check.environment.as_deref().is_some_and(|name| same_name(name, from))) {
        check.environment = Some(to.to_string());
    }
    write(ws, collection, checks)
}

pub fn remove_check(ws: &Workspace, request: &ItemPath) -> Result<()> {
    let _guard = SAVE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut checks = read(ws, request.collection())?;
    checks.retain(|c| !same_name(&c.request, request.as_str()));
    forget_approval(ws, &JobId::Check(request.as_str().to_string()))?;
    write(ws, request.collection(), checks)
}
