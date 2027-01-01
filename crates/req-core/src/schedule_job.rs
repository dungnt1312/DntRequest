//! One run of a job: a panel refresh or a request check. By itself it sends the saved request
//! through the gateway as `Caller::Schedule`; nobody can be asked, so an `ask` policy is a "no".

use crate::caller_policy::Caller;
use crate::collection_runner::{RunOptions, run_collection};
use crate::dashboard_panel_extract::extract;
use crate::dashboard_panel_store::{Panel, PanelRef, load_panel};
use crate::item_path::ItemPath;
use crate::project_ref::ProjectKey;
use crate::request_log_store::RequestLog;
use crate::scheduled_check_store::{ScheduledCheck, find_check};
use crate::hook_review::HOOK_WAITS;
use crate::hook_run_note::failure_of;
use crate::run_report::{CAPTURE_NOT_STORED, HOOK_WRITE_NOT_STORED, note_of, save_report};
use crate::captured_values::mask_kept;
use crate::schedule_approvals::{LoadedJob, load_job, pause_reason};
use crate::secret_mask::SecretSet;
use crate::send_gateway::{ConfirmSend, SendContext, SendOutcome, send_saved};
use crate::send_record::MaskedSendRecord;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::sync::Arc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JobId {
    Panel(PanelRef),
    /// The checked request or folder.
    Check(String),
    /// `ReqStudio.exe run` of a folder or collection with this environment. No timer runs it; it only
    /// has an approval like the others.
    CommandLine { path: String, environment: Option<String> },
}

/// On whose behalf a job runs.
pub(crate) enum RunBy {
    /// By itself; needs the user's approval and a policy that lets schedules send.
    Schedule,
    /// "Refresh now" / "Run now": one ordinary send of the user, who can be asked.
    User(ConfirmSend),
}

/// One run of a folder: every request with its assertions. The report is kept like any other.
pub(crate) fn run_folder(ws: &Workspace, log: &Arc<RequestLog>, job: &LoadedJob, by: &RunBy) -> Result<()> {
    let (caller, context) = context_of(ws, log, job, by);
    let options = RunOptions { environment: job.environment.clone(), ..Default::default() };
    let report = run_collection(&context, &job.target, &job.requests, &options, caller, |_| {})?;
    save_report(ws, &report)?;
    let (summary, failed) = (report.summary(), report.failed_paths());
    // Both: the value that is missing may be why something failed.
    let failure = (!failed.is_empty() || report.stopped.is_some()).then(|| format!("{} of {} requests failed: {}", summary.failed + summary.errors, report.results.len(), failed.join(", ")));
    let about = |what: &str, paths: Vec<String>| (!paths.is_empty()).then(|| format!("{what}: {}", paths.join(", ")));
    let waiting = [(HOOK_WAITS, report.waiting_paths()), (CAPTURE_NOT_STORED, report.unconfirmed_paths()), (HOOK_WRITE_NOT_STORED, report.hook_write_paths())];
    let left_out = report.results.iter().filter(|result| result.left_out_by_hooks > 0).filter_map(|result| Some(format!("{}: {}", result.path, result.note.as_ref()?)));
    let problems: Vec<String> = failure.into_iter().chain(waiting.into_iter().filter_map(|(what, paths)| about(what, paths))).chain(left_out).collect();
    ensure!(problems.is_empty(), problems.join("; "));
    Ok(())
}

pub(crate) struct JobRun {
    pub status: Option<u16>,
    /// `None` = it went as expected.
    pub error: Option<String>,
}

fn context_of(ws: &Workspace, log: &Arc<RequestLog>, job: &LoadedJob, by: &RunBy) -> (Caller, SendContext) {
    let (caller, confirm): (Caller, ConfirmSend) = match by {
        RunBy::Schedule => (Caller::Schedule, Arc::new(|_| false)),
        RunBy::User(confirm) => (Caller::User, confirm.clone()),
    };
    let mut context = SendContext::new(ws.clone(), confirm);
    context.timeout = TIMEOUT;
    context.log = Some(log.clone());
    context.checked_environment = job.variables.clone();
    (caller, context)
}

pub(crate) fn send(ws: &Workspace, log: &Arc<RequestLog>, job: &LoadedJob, by: &RunBy) -> Result<Box<MaskedSendRecord>> {
    let (caller, mut context) = context_of(ws, log, job, by);
    let planned = job.requests.first().context("the job names no request")?;
    context.inherited = Some(planned.inherited.clone());
    match send_saved(&context, &planned.path, &planned.doc, job.environment.as_deref(), caller) {
        SendOutcome::Sent { record, .. } => Ok(record),
        SendOutcome::Blocked { reason, .. } | SendOutcome::Denied { reason, .. } => Err(anyhow!(reason)),
        SendOutcome::Failed { error, .. } => Err(anyhow!(error)),
    }
}

/// Stores the points of one refresh. They come from the masked body, so no secret is stored.
pub(crate) fn store_points(ws: &Workspace, log: &RequestLog, id: &PanelRef, panel: &Panel, record: &MaskedSendRecord) -> Result<()> {
    let status = record.status;
    ensure!(status.is_some_and(|s| (200..300).contains(&s)), "the request answered {}", status.unwrap_or_default());
    if panel.response_value.is_some() {
        // Logging the answer has collected its value.
        return Ok(());
    }
    ensure!(!record.response_truncated, "the response is too large for a panel (over 256 KB)");
    let Some(body) = &record.response_body else { bail!("the response is not text") };
    let body = serde_json::from_str(body).context("the response is not JSON")?;
    let points = extract(&panel.rule, &body)?;
    // Once more after decoding: a label may only now read as a value.
    let mut mask = SecretSet::default();
    TrustedCollection::open(ws, &id.collection)?.add_all_secrets(&mut mask);
    mask_kept(ws, &mut mask);
    let samples: Vec<_> = points.into_iter().map(|p| (record.at_unix_ms, mask.mask(&p.x), p.y)).collect();
    log.add_samples(&ProjectKey::of(ws), &id.key(), &samples)
}

fn refresh(ws: &Workspace, log: &Arc<RequestLog>, id: &PanelRef, panel: &Panel, sent: Result<Box<MaskedSendRecord>>) -> (Option<u16>, Result<()>) {
    let record = match sent {
        Ok(record) => record,
        Err(error) => return (None, Err(error)),
    };
    let status = record.status;
    let stored = store_points(ws, log, id, panel, &record);
    // The points are there, but what the hooks did not do may be why they are old or wrong.
    let of_hooks: Vec<String> = failure_of(&record.hooks).into_iter().chain(note_of(&record)).collect();
    (status, stored.and_then(|()| if of_hooks.is_empty() { Ok(()) } else { Err(anyhow!(of_hooks.join("; "))) }))
}

fn check(check: &ScheduledCheck, sent: Result<Box<MaskedSendRecord>>) -> JobRun {
    match sent {
        Ok(record) => {
            let status = record.status;
            let failed_test = record.tests.iter().find(|t| !t.passed).map(|t| format!("assertion failed: {}", t.name));
            let wrong_status = (status != Some(check.expect_status)).then(|| format!("expected status {}, got {}", check.expect_status, status.unwrap_or_default()));
            let missing = note_of(&record).map(|note| format!("{}: {note}", check.request));
            let problems: Vec<String> = wrong_status.or(failed_test).or_else(|| failure_of(&record.hooks)).into_iter().chain(missing).collect();
            let error = (!problems.is_empty()).then(|| problems.join("; "));
            JobRun { status, error }
        }
        Err(error) => JobRun { status: None, error: Some(format!("{error:#}")) },
    }
}

/// `Err` = paused: the user has not approved the job as it is now, and nothing was sent.
pub(crate) fn run_job(ws: &Workspace, log: &Arc<RequestLog>, job: &JobId, by: &RunBy) -> Result<JobRun, String> {
    let failed = |error: anyhow::Error| JobRun { status: None, error: Some(format!("{error:#}")) };
    let loaded = match load_job(ws, job) {
        Ok(loaded) => loaded,
        Err(error) => return Ok(failed(error)),
    };
    if matches!(by, RunBy::Schedule)
        && let Some(reason) = pause_reason(ws, job, &loaded).unwrap_or_else(|error| Some(format!("{error:#}")))
    {
        return Err(reason);
    }
    if loaded.folder {
        return Ok(run_folder(ws, log, &loaded, by).map_or_else(failed, |()| JobRun { status: None, error: None }));
    }
    let sent = send(ws, log, &loaded, by);
    Ok(match job {
        JobId::Panel(id) => match load_panel(ws, id) {
            Ok(panel) => {
                let (status, result) = refresh(ws, log, id, &panel, sent);
                JobRun { status, error: result.err().map(|e| format!("{e:#}")) }
            }
            Err(error) => failed(error),
        },
        JobId::Check(request) => match ItemPath::parse(request).ok().and_then(|p| find_check(ws, &p)) {
            Some(found) => check(&found, sent),
            None => failed(anyhow!("the check no longer exists")),
        },
        JobId::CommandLine { .. } => failed(anyhow!("this runs from the command line only")),
    })
}
