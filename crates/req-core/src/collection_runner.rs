//! Runs the requests of a folder one after the other through the send gateway, as whoever started the
//! run, and reports what happened. Blocking: call it off the UI thread. `SendContext::cancel` stops it.

use crate::app_paths::now_ms;
use crate::caller_policy::Caller;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_run_approval::ask_for_run;
use crate::collection_run_plan::{MAX_DELAY_MS, MAX_ITERATIONS};
use crate::hook_review::HOOK_WAITS;
use crate::hook_run_note::{failure_of, left_out_by};
use crate::item_path::ItemPath;
use crate::request_model::RunCondition;
use crate::run_report::{RunOutcome, RunReport, RunResult, note_of};
use crate::run_report_for_agents::result_for_agents;
use crate::run_scope::{RunScope, new_run_id};
use crate::send_gateway::{SendContext, SendOutcome, send_saved};
use crate::send_gateway_commands::is_from_command;
use crate::send_target::load_target;
use crate::trusted_collection_store::TrustedCollection;
use anyhow::{Context, Result, ensure};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub use crate::collection_run_plan::{PlannedRequest, RunOptions, plan_run};

/// Of all requests and iterations together.
const MAX_AGENT_RUN_ASSERTIONS: usize = 1000;

pub enum RunEvent<'a> {
    Started { id: &'a str, total: usize },
    /// A request goes out; `iteration` counts from 1.
    Sending { iteration: u32, path: &'a ItemPath },
    Done(&'a RunResult),
}

fn cancelled(ctx: &SendContext) -> bool {
    ctx.cancel.as_ref().is_some_and(|flag| flag.load(Ordering::SeqCst))
}

/// Whether the wait ended by itself.
fn pause(ctx: &SendContext, delay: Duration) -> bool {
    let until = Instant::now() + delay;
    while !cancelled(ctx) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
    false
}

/// Why the request is left out; `None` = the condition holds.
fn unmet(ctx: &SendContext, planned: &PlannedRequest, environment: Option<&str>, condition: &RunCondition) -> Result<Option<String>> {
    let name = condition.variable.trim();
    ensure!(!name.is_empty(), "the run condition names no variable");
    let mut target = load_target(ctx, Some(planned.path.collection()), Some(&planned.path), environment)?;
    let scope = target.scope_for(ctx.run.as_deref())?;
    // Whether the request was sent would tell whether the value is the right one.
    ensure!(condition.equals.is_none() || !scope.variables.iter().any(|v| v.secret && v.key.trim() == name), "the condition compares the secret variable \"{name}\"; it can only ask whether that has a value");
    let vars = scope.vars();
    let not_set = scope.variables.iter().any(|v| is_from_command(v) && v.key.trim() == name) && target.commands.is_missing(name);
    let value = vars.get(name).filter(|value| !value.is_empty() && !not_set);
    Ok(match (&condition.equals, value) {
        (_, None) => Some(format!("{name} has no value")),
        (Some(wanted), Some(value)) if wanted != value => Some(format!("{name} has another value")),
        _ => None,
    })
}

fn send_one(ctx: &SendContext, planned: &PlannedRequest, environment: Option<&str>, caller: Caller, iteration: u32) -> RunResult {
    let mut result = RunResult { iteration, path: planned.path.as_str().to_string(), method: planned.doc.method.clone(), at_ms: now_ms(), ..Default::default() };
    if let Some(condition) = &planned.doc.run.only_if {
        match unmet(ctx, planned, environment, condition) {
            Ok(None) => {}
            Ok(Some(why)) => {
                (result.outcome, result.error) = (RunOutcome::Skipped, Some(why));
                return result;
            }
            Err(error) => {
                (result.outcome, result.error) = (RunOutcome::Error, Some(format!("{error:#}")));
                return result;
            }
        }
    }
    let outcome = send_saved(ctx, &planned.path, &planned.doc, environment, caller);
    let record = outcome.record();
    result.at_ms = record.at_unix_ms;
    (result.method, result.url) = (record.method.clone(), record.url.clone());
    (result.status, result.duration_ms) = (record.status, record.duration_ms);
    (result.tests, result.captures) = (record.tests.clone(), record.captures.clone());
    result.note = note_of(record);
    (result.hooks, result.left_out_by_hooks) = (record.hooks.len() as u32, left_out_by(&record.hooks).len() as u32);
    if !matches!(outcome, SendOutcome::Sent { .. }) {
        (result.outcome, result.error) = (RunOutcome::Error, record.error.clone());
        result.hook_waits = result.error.as_ref().is_some_and(|error| error.starts_with(HOOK_WAITS));
        return result;
    }
    // The answer came, so it is one of those after it.
    result.hook_error = failure_of(&record.hooks);
    result.judge();
    result
}

/// Sends `plan` as `caller`. `Err` = nothing was sent: a wrong option, a policy that says no, or a
/// user who did. Whatever goes wrong with a single request is in the report.
pub fn run_collection(ctx: &SendContext, target: &ItemPath, plan: &[PlannedRequest], options: &RunOptions, caller: Caller, mut on_event: impl FnMut(RunEvent)) -> Result<RunReport> {
    ensure!((1..=MAX_ITERATIONS).contains(&options.iterations), "the number of iterations must be between 1 and {MAX_ITERATIONS}");
    ensure!(options.delay_ms <= MAX_DELAY_MS, "the delay can be at most {MAX_DELAY_MS} ms");
    let selected: Vec<&PlannedRequest> = plan.iter().filter(|planned| options.selects(planned)).collect();
    ensure!(!selected.is_empty(), "there is no request to run in {target}");
    ensure!(target.parent().is_some() || ctx.workspace.folder(target)?.is_dir(), "a request outside a collection cannot be run");
    let checks = selected.iter().map(|p| p.doc.assertions.iter().filter(|a| a.enabled).count()).sum::<usize>() * options.iterations as usize;
    ensure!(!caller.is_agent() || checks <= MAX_AGENT_RUN_ASSERTIONS, "this run would check {checks} assertions; an agent's run can have at most {MAX_AGENT_RUN_ASSERTIONS} assertions");
    let store = CollectionEnvironments::open(&ctx.workspace, target.collection())?;
    let environment = match options.environment.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => Some(store.find(name)?.or_else(|| ctx.staged.name_of(target.collection(), name)).with_context(|| format!("environment not found: {name}"))?),
        None => None,
    };
    let environment = environment.as_deref();
    let cookies = match options.use_environment_cookies {
        true => None,
        false => Some(TrustedCollection::open(&ctx.workspace, target.collection())?.cookie_jar().jar(environment)?),
    };
    let mut scope = RunScope::new(new_run_id()?, cookies);
    scope.keep_existing_secrets = options.keep_existing_secrets;
    if caller == Caller::Schedule {
        scope.requests = selected.iter().map(|planned| (*planned).clone()).collect();
    }
    ask_for_run(ctx, &mut scope, target, &selected, environment, caller, options.iterations)?;
    let mut report = RunReport {
        id: scope.id.clone(),
        target: target.as_str().to_string(),
        environment: environment.map(String::from),
        caller: caller.to_string(),
        started_ms: now_ms(),
        iterations: options.iterations,
        ..Default::default()
    };
    on_event(RunEvent::Started { id: &report.id, total: selected.len() * options.iterations as usize });
    let mut ctx = SendContext { run: Some(Arc::new(scope)), ..ctx.clone() };
    'run: for iteration in 1..=options.iterations {
        for planned in &selected {
            if !report.results.is_empty() && !pause(&ctx, Duration::from_millis(options.delay_ms)) || cancelled(&ctx) {
                report.stopped = Some("cancelled".into());
                break 'run;
            }
            on_event(RunEvent::Sending { iteration, path: &planned.path });
            ctx.inherited = Some(planned.inherited.clone());
            let result = send_one(&ctx, planned, environment, caller, iteration);
            on_event(RunEvent::Done(&result));
            // How far the run of an agent goes must not tell it that a hook failed.
            let failed = if caller.is_agent() { result_for_agents(&result).outcome } else { result.outcome }.is_failure();
            report.results.push(result);
            if cancelled(&ctx) {
                report.stopped = Some("cancelled".into());
                break 'run;
            }
            if failed && options.stop_on_failure {
                report.stopped = Some(format!("stopped after {} failed", planned.path));
                break 'run;
            }
        }
    }
    report.finished_ms = now_ms();
    // A value captured late may stand in something reported earlier. Unreadable secrets: each part
    // was masked when it was made.
    if let Ok(secrets) = workspace_secrets(&ctx.workspace) {
        report.mask(&secrets);
    }
    Ok(report)
}
