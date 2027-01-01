//! The user's yes to a job that runs by itself, and what follows saving one: a job with an interval sends
//! nothing before that yes, and the runner makes its first run right after it.

use crate::schedule_approvals::{approval_needed, load_job, prepare_approval, yes_needed};
use crate::schedule_job::JobId;
use crate::send_gateway::ConfirmSend;
use crate::workspace_store::Workspace;
use anyhow::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Approval {
    /// Approved as it is now: nobody was asked.
    AlreadyGiven,
    Given,
    Refused,
}

/// Shows the user what the job would send again and again. Waits for the answer. For a click of the user only.
pub fn approve_job(ws: &Workspace, job: &JobId, ask: &ConfirmSend) -> Result<Approval> {
    if yes_needed(ws, job).is_none() {
        return Ok(Approval::AlreadyGiven);
    }
    let prepared = prepare_approval(ws, job)?;
    // By the setting it runs already: the click of the user is the yes, and there is nothing to ask.
    if approval_needed(ws, job).is_some() && !ask(&prepared.question) {
        return Ok(Approval::Refused);
    }
    prepared.commit(ws)?;
    Ok(Approval::Given)
}

/// Call when the user saved the check or panel `job`. Without an interval it is `run_now` at once, as a send of the user.
pub fn start_saved_job(ws: &Workspace, job: JobId, ask: &ConfirmSend, run_now: impl FnOnce(JobId)) -> Result<()> {
    if load_job(ws, &job)?.every_minutes.is_some() {
        return approve_job(ws, &job, ask).map(|_| ());
    }
    run_now(job);
    Ok(())
}
