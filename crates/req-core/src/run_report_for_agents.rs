//! A run report as a tool may give it to an agent. The stored one is for the user and says what the hooks did; for an agent that
//! would be the answer to a question about a secret (`hook_output_for_agents`), also when somebody else started the run.

use crate::hook_output_for_agents::error_for_agents;
use crate::request_captures::captures_for_agents;
use crate::run_report::{RunReport, RunResult, notes_of_captures};

const CHANGED: &str = "(not shown: hooks ran around this request)";
const ENDED_EARLY: &str = "ended early";
pub(crate) const NOTE: &str = "Hooks ran in this run. Whether one of them failed after an answer, wants to write a variable, or left something out, only the user can see, in the app. A request counts here by its answer alone.";

pub(crate) fn result_for_agents(result: &RunResult) -> RunResult {
    let mut shown = RunResult { hook_error: None, hooks: 0, left_out_by_hooks: 0, captures: captures_for_agents(&result.captures), ..result.clone() };
    let notes = notes_of_captures(&shown.captures);
    shown.note = (!notes.is_empty()).then(|| notes.join("; "));
    shown.error = shown.error.as_deref().map(error_for_agents);
    if shown.status.is_some() {
        shown.judge();
    }
    if result.hooks > 0 {
        (shown.url, shown.method) = (CHANGED.into(), CHANGED.into());
    }
    shown
}

pub(crate) fn report_for_agents(report: &RunReport) -> RunReport {
    let results: Vec<RunResult> = report.results.iter().map(result_for_agents).collect();
    // The last request passed as far as an agent can see, so the reason was a hook, or the user.
    let is_unexplained = report.results.iter().any(|result| result.hooks > 0) && results.last().is_none_or(|last| !last.outcome.is_failure());
    let stopped = report.stopped.clone().map(|reason| if is_unexplained { ENDED_EARLY.to_string() } else { reason });
    RunReport { results, stopped, ..report.clone() }
}
