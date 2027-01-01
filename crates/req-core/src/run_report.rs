//! The result of one collection run, masked, and where it is kept: `<app data>/runs/<id>.json`, the
//! newest ones only, each bound to the workspace it ran in.

use crate::app_paths::write_file_atomic;
use crate::hook_run_note::left_out_by;
use crate::request_assertions::AssertionResult;
use crate::request_captures::CaptureResult;
use crate::secret_mask::SecretSet;
use crate::send_record::MaskedSendRecord;
use crate::trusted_collection_store::root_key;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_REPORTS: usize = 200;
/// What a report says about a request whose capture waits for the user (`capture_approvals`).
pub const CAPTURE_NOT_STORED: &str = "capture not stored (needs confirmation)";
/// The same for a variable that a hook writes (`hook_write_approvals`).
pub const HOOK_WRITE_NOT_STORED: &str = "variable of a hook not stored (needs confirmation)";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunOutcome {
    Passed,
    Failed,
    /// Its condition did not hold.
    Skipped,
    /// Nothing came back: blocked, denied, no connection.
    #[default]
    Error,
}

impl RunOutcome {
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Failed | Self::Error)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunResult {
    pub iteration: u32,
    pub path: String,
    pub method: String,
    pub url: String,
    pub outcome: RunOutcome,
    pub status: Option<u16>,
    pub duration_ms: u64,
    /// Why it was skipped or failed, apart from the assertions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<AssertionResult>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub captures: Vec<CaptureResult>,
    /// What the user has to know although the request may have passed: `CAPTURE_NOT_STORED` and the names, and what its
    /// hooks left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// A hook after the answer failed: `failure_of`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_error: Option<String>,
    /// Not sent: a hook of it waits for the user's review.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hook_waits: bool,
    /// How much its hooks did not send or keep (`HookRunNote::left_out`); `note` says what.
    #[serde(skip_serializing_if = "is_zero")]
    pub left_out_by_hooks: u32,
    /// How many hooks ran around it.
    #[serde(skip_serializing_if = "is_zero")]
    pub hooks: u32,
    /// With the run's id: the row of the request log.
    pub at_ms: u64,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl RunResult {
    /// Or a variable of a hook.
    pub fn lacks_a_capture(&self) -> bool {
        self.captures.iter().any(|capture| capture.needs_confirmation)
    }

    /// Whether it passed, told from the answer, the captures and what a hook said. Without assertions the status decides.
    pub(crate) fn judge(&mut self) {
        let capture_error = self.captures.iter().find_map(|c| c.error.as_ref().map(|error| format!("capture into {}: {error}", c.into)));
        let status_ok = !self.tests.is_empty() || self.status.is_some_and(|status| status < 400);
        let passed = status_ok && capture_error.is_none() && self.hook_error.is_none() && self.tests.iter().all(|t| t.passed);
        self.outcome = if passed { RunOutcome::Passed } else { RunOutcome::Failed };
        self.error = capture_error.or_else(|| (!status_ok).then(|| format!("the server answered {}", self.status.unwrap_or_default()))).or_else(|| self.hook_error.clone());
    }
}

/// `None` when every capture was stored, or was left out for another reason.
pub(crate) fn capture_note(captures: &[CaptureResult]) -> Option<String> {
    let notes: Vec<String> = [(false, CAPTURE_NOT_STORED), (true, HOOK_WRITE_NOT_STORED)].into_iter().filter_map(|(by_hook, what)| {
        let names: Vec<&str> = captures.iter().filter(|capture| capture.needs_confirmation && capture.by_hook == by_hook).map(|capture| capture.into.as_str()).collect();
        (!names.is_empty()).then(|| format!("{what}: {}", names.join(", ")))
    }).collect();
    (!notes.is_empty()).then(|| notes.join("; "))
}

/// `capture_note`, and which values were kept but not as secrets.
pub(crate) fn notes_of_captures(captures: &[CaptureResult]) -> Vec<String> {
    let visible = captures.iter().filter_map(|capture| Some(format!("capture into {}: {}", capture.into, capture.note.as_ref()?)));
    capture_note(captures).into_iter().chain(visible).collect()
}

/// All a run says about the send although it may have passed.
pub(crate) fn note_of(record: &MaskedSendRecord) -> Option<String> {
    let notes: Vec<String> = notes_of_captures(&record.captures).into_iter().chain(left_out_by(&record.hooks)).collect();
    (!notes.is_empty()).then(|| notes.join("; "))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunReport {
    pub id: String,
    /// Folder, collection or request that was run.
    pub target: String,
    pub environment: Option<String>,
    pub caller: String,
    pub started_ms: u64,
    pub finished_ms: u64,
    pub iterations: u32,
    /// Why it ended before all requests were sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    pub results: Vec<RunResult>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RunSummary {
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub skipped: usize,
    pub tests_passed: usize,
    pub tests_failed: usize,
    /// Captures that were not stored because each needs the user's confirmation.
    pub captures_not_stored: usize,
    pub needs_the_user: NeedsTheUser,
}

/// What nobody but the user can change, counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NeedsTheUser {
    /// Captures that wait for a confirmation.
    pub captures: usize,
    /// Variables a hook wants to write, which wait for a confirmation.
    pub hook_writes: usize,
    /// Requests that were not sent because a hook of theirs waits for a review.
    pub waiting_hooks: usize,
    /// Requests a hook wanted to send and values it wanted kept, which were left out.
    #[serde(skip_serializing_if = "is_none")]
    pub left_out_by_hooks: usize,
}

fn is_none(count: &usize) -> bool {
    *count == 0
}

impl NeedsTheUser {
    pub fn is_nothing(self) -> bool {
        self == Self::default()
    }

    /// One text for each kind.
    pub fn texts(self) -> Vec<String> {
        let text = |count: usize, one: &str, more: &str| (count > 0).then(|| format!("{count} {}", if count == 1 { one } else { more }));
        [
            text(self.captures, "capture not stored (needs confirmation)", "captures not stored (needs confirmation)"),
            text(self.hook_writes, "variable of a hook not stored (needs confirmation)", "variables of hooks not stored (needs confirmation)"),
            text(self.waiting_hooks, "request not sent (a hook waits for your review)", "requests not sent (a hook waits for your review)"),
            text(self.left_out_by_hooks, "step of a hook left out (see the note of the request)", "steps of hooks left out (see the notes of the requests)"),
        ].into_iter().flatten().collect()
    }
}

impl RunSummary {
    pub fn add(&mut self, result: &RunResult) {
        match result.outcome {
            RunOutcome::Passed => self.passed += 1,
            RunOutcome::Failed => self.failed += 1,
            RunOutcome::Error => self.errors += 1,
            RunOutcome::Skipped => self.skipped += 1,
        }
        let passed = result.tests.iter().filter(|t| t.passed).count();
        self.tests_passed += passed;
        self.tests_failed += result.tests.len() - passed;
        let open = |by_hook: bool| result.captures.iter().filter(|capture| capture.needs_confirmation && capture.by_hook == by_hook).count();
        let needs = &mut self.needs_the_user;
        needs.captures += open(false);
        needs.hook_writes += open(true);
        needs.waiting_hooks += usize::from(result.hook_waits);
        needs.left_out_by_hooks += result.left_out_by_hooks as usize;
        self.captures_not_stored = needs.captures;
    }
}

impl RunReport {
    pub fn summary(&self) -> RunSummary {
        let mut summary = RunSummary::default();
        self.results.iter().for_each(|result| summary.add(result));
        summary
    }

    /// Nothing failed, it was not ended early, no capture was left out for want of a confirmation, and nothing a hook wanted.
    pub fn is_success(&self) -> bool {
        self.stopped.is_none() && !self.results.iter().any(|r| r.outcome.is_failure() || r.lacks_a_capture() || r.left_out_by_hooks > 0)
    }

    /// Paths of requests with a failure, each once.
    pub fn failed_paths(&self) -> Vec<String> {
        self.paths_of(|r| r.outcome.is_failure())
    }

    /// Paths of requests with a capture that waits for the user, each once.
    pub fn unconfirmed_paths(&self) -> Vec<String> {
        self.paths_of(|r| r.captures.iter().any(|capture| capture.needs_confirmation && !capture.by_hook))
    }

    /// Paths of requests with a variable of a hook that waits for the user, each once.
    pub fn hook_write_paths(&self) -> Vec<String> {
        self.paths_of(|r| r.captures.iter().any(|capture| capture.needs_confirmation && capture.by_hook))
    }

    /// Paths of requests with a hook that waits for the user, each once.
    pub fn waiting_paths(&self) -> Vec<String> {
        self.paths_of(|r| r.hook_waits)
    }

    /// Paths of requests whose hooks left something out, each once.
    pub fn left_out_paths(&self) -> Vec<String> {
        self.paths_of(|r| r.left_out_by_hooks > 0)
    }

    fn paths_of(&self, wanted: impl Fn(&RunResult) -> bool) -> Vec<String> {
        let mut paths: Vec<String> = self.results.iter().filter(|r| wanted(r)).map(|r| r.path.clone()).collect();
        let mut seen = std::collections::HashSet::new();
        paths.retain(|path| seen.insert(path.clone()));
        paths
    }

    pub(crate) fn mask(&mut self, secrets: &SecretSet) {
        let mask = |text: &mut String| *text = secrets.mask(text);
        for result in &mut self.results {
            mask(&mut result.url);
            result.error.iter_mut().chain(&mut result.note).chain(&mut result.hook_error).for_each(mask);
            for test in &mut result.tests {
                [&mut test.name, &mut test.expected].into_iter().chain(&mut test.actual).chain(&mut test.error).for_each(mask);
            }
            result.captures.iter_mut().flat_map(|c| c.error.iter_mut().chain(&mut c.warning)).for_each(mask);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    workspace: String,
    report: RunReport,
}

fn runs_dir(ws: &Workspace) -> PathBuf {
    ws.data_dir().join("runs")
}

/// Only what `new_run_id` makes, since the id becomes a file name.
fn is_run_id(id: &str) -> bool {
    id.strip_prefix("run-").is_some_and(|rest| (20..40).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
}

/// File names, oldest first.
fn stored_ids(ws: &Workspace) -> Vec<String> {
    let entries = std::fs::read_dir(runs_dir(ws)).into_iter().flatten().flatten();
    let mut ids: Vec<String> = entries.filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".json")?.to_string())).filter(|id| is_run_id(id)).collect();
    ids.sort();
    ids
}

/// Keeps the report; the oldest ones beyond the limit go.
pub fn save_report(ws: &Workspace, report: &RunReport) -> Result<()> {
    ensure!(is_run_id(&report.id), "invalid run id");
    let dir = runs_dir(ws);
    let text = serde_json::to_vec(&Stored { workspace: root_key(ws)?, report: report.clone() })?;
    std::fs::create_dir_all(&dir).and_then(|()| write_file_atomic(&dir.join(format!("{}.json", report.id)), &text)).context("couldn't save the run report")?;
    let ids = stored_ids(ws);
    for id in ids.iter().take(ids.len().saturating_sub(MAX_REPORTS)) {
        // Tried again after the next run.
        let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    }
    Ok(())
}

pub fn load_report(ws: &Workspace, id: &str) -> Result<RunReport> {
    ensure!(is_run_id(id), "invalid run id: {id}");
    let text = std::fs::read(runs_dir(ws).join(format!("{id}.json"))).with_context(|| format!("run not found: {id}"))?;
    let stored: Stored = serde_json::from_slice(&text).with_context(|| format!("the report {id} is damaged"))?;
    ensure!(stored.workspace == root_key(ws)?, "run not found: {id}");
    Ok(stored.report)
}

/// The newest reports of this workspace, newest first.
pub fn recent_reports(ws: &Workspace, limit: usize) -> Vec<RunReport> {
    stored_ids(ws).iter().rev().filter_map(|id| load_report(ws, id).ok()).take(limit).collect()
}
