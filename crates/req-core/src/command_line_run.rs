//! `ReqStudio.exe run <folder>`: a collection run without a window, for scripts and CI. Nobody may be
//! there to answer, so it runs with the rights of a schedule and, like one, only what the user approved
//! in the app as it is now (`approved_command_line_plan`). Exit codes: 0 all passed, 1 something
//! failed, 2 it could not run, 3 something waits for the user: a capture or a variable of a hook that was not stored, a
//! hook to review, or something a hook wanted to send or keep that was left out. The output comes from the masked report only.

use crate::caller_policy::{Access, Caller};
use crate::collection_runner::{RunEvent, RunOptions, plan_run, run_collection};
use crate::collection_settings::CollectionSettings;
use crate::item_path::ItemPath;
use crate::request_log_store::RequestLog;
use crate::run_report::{NeedsTheUser, RunOutcome, RunReport, RunResult, save_report};
use crate::run_report_export::{ReportFormat, export_report};
use crate::schedule_approvals::approved_command_line_plan;
use crate::send_gateway::SendContext;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const USAGE: &str = "Usage: ReqStudio.exe run <collection or folder path> [options]
  --env <name>                 environment; default is the collection's default one, set in the app in
                               collection settings (not the one chosen in a panel)
  --workspace <folder>         default is the project open in the app; needed when several are open there
  --profile <name or id>       the profile whose secrets, approvals and settings are used; default is Default
  --iterations <n>             default 1
  --delay <ms>                 pause between requests
  --stop-on-failure            end the run at the first failure
  --use-environment-cookies    use and change the stored cookies instead of a copy
  --allow-overwrite-secrets    let the approved captures replace secrets that already have a
                               value; without it such a capture is skipped with a warning
  --report <junit|json> <file> write a report; may be given more than once
Only what you approved runs: open the folder in the app, choose the environment and press
\"Approve for command line\" in the Run tab. An approval also covers the folders inside. Any
change to a request, its folder settings or its destination needs a new approval.
Exit code: 0 all passed, 1 a request or assertion failed, 2 the run could not start or is not approved,
3 a capture was not stored because you have not confirmed it, or a variable that a hook writes, or a
request was not sent because a hook of it waits for your review, or a hook wanted to send or keep something that was
left out (also when something failed as well).";

const NEEDS_THE_USER: i32 = 3;
const CONFIRM_HINT: &str = "The values of these captures were not kept, so later requests used the old ones. Confirm them in the app: Approvals, or the Captures section of the request.";
const HOOK_WRITE_HINT: &str = "The values that a hook wrote into these variables were not kept. Confirm them in the app: Approvals.";
const LEFT_OUT_HINT: &str = "A hook wanted to send a request or keep a value, which was not done, so the run may have gone on with old values. The lines above say what and why. In a run a hook can send only requests of that run, as you approved them.";
const WAITING_HOOK_HINT: &str = "A hook runs only after you read and approved it, also here. Open Approvals in the app.";

const POLICY_HINT: &str = "A run from the command line has the rights of a schedule. To let it send, set Schedules to Allow for this environment in the app: settings of the collection > Access > Who can send.";

struct Arguments {
    path: ItemPath,
    workspace: Option<PathBuf>,
    options: RunOptions,
    reports: Vec<(ReportFormat, PathBuf)>,
}

/// `args` without the program and `run`.
fn parse(args: &[String]) -> Result<Arguments> {
    let (mut path, mut workspace, mut reports) = (None, None, Vec::new());
    let mut options = RunOptions { keep_existing_secrets: true, ..Default::default() };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |what: &str| rest.next().cloned().ok_or_else(|| anyhow!("{arg} needs {what}"));
        match arg.as_str() {
            "--env" => options.environment = Some(value("the name of an environment")?),
            "--workspace" => workspace = Some(PathBuf::from(value("a folder")?)),
            "--iterations" => options.iterations = value("a number")?.parse().context("--iterations needs a number")?,
            "--delay" => options.delay_ms = value("a number of milliseconds")?.parse().context("--delay needs a number of milliseconds")?,
            "--stop-on-failure" => options.stop_on_failure = true,
            "--allow-overwrite-secrets" => options.keep_existing_secrets = false,
            "--use-environment-cookies" => options.use_environment_cookies = true,
            "--report" => {
                let format = match value("a format and a file")?.as_str() {
                    "junit" => ReportFormat::Junit,
                    "json" => ReportFormat::Json,
                    other => bail!("unknown report format \"{other}\": use junit or json"),
                };
                reports.push((format, PathBuf::from(value("a file after the format")?)));
            }
            option if option.starts_with("--") => bail!("unknown option {option}"),
            _ if path.is_some() => bail!("only one path can be run; put quotes around a path with spaces"),
            text => path = Some(ItemPath::parse(text.replace('\\', "/").trim_end_matches('/'))?),
        }
    }
    Ok(Arguments { path: path.context("the path of a collection or folder is missing")?, workspace, options, reports })
}

/// Texts of a server must not steer the terminal.
fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn print_result(out: &mut dyn Write, result: &RunResult, iterations: u32) -> std::io::Result<()> {
    let mark = match result.outcome {
        RunOutcome::Passed => "PASS",
        RunOutcome::Failed => "FAIL",
        RunOutcome::Skipped => "SKIP",
        RunOutcome::Error => "ERROR",
    };
    let turn = if iterations > 1 { format!("[{}] ", result.iteration) } else { String::new() };
    let status = result.status.map(|status| format!("  {status}, {} ms", result.duration_ms)).unwrap_or_default();
    writeln!(out, "{mark:<5} {turn}{}{status}", plain(&result.path))?;
    if let Some(error) = &result.error {
        writeln!(out, "        {}", plain(error))?;
    }
    if let Some(note) = &result.note {
        writeln!(out, "        {}", plain(note))?;
    }
    for capture in &result.captures {
        if let Some(warning) = &capture.warning {
            writeln!(out, "        warning: {}", plain(warning))?;
        }
    }
    for test in result.tests.iter().filter(|t| !t.passed) {
        let why = test.error.clone().unwrap_or_else(|| format!("got {}", test.actual.as_deref().unwrap_or("nothing")));
        writeln!(out, "        assertion failed: {}: {}", plain(&test.name), plain(&why))?;
    }
    Ok(())
}

fn run(args: &[String], default_workspace: Option<&Path>, data_dir: &Path, out: &mut dyn Write) -> Result<RunReport> {
    let Arguments { path, workspace, mut options, reports } = parse(args).map_err(|error| anyhow!("{error:#}\n\n{USAGE}"))?;
    let root = workspace.or_else(|| default_workspace.map(Path::to_path_buf)).context("Several projects are open; add --workspace <folder>")?;
    ensure!(root.is_dir(), "workspace folder not found: {}", root.display());
    let ws = Workspace::open(root)?.with_data_dir(data_dir);
    // Says what is wrong with the path itself.
    plan_run(&ws, &path)?;
    if options.environment.is_none() {
        options.environment = CollectionSettings::load_or_create(&ws, path.collection())?.default_environment;
    }
    if let Some(name) = &options.environment {
        let (production, policy) = TrustedCollection::open(&ws, path.collection())?.environment_policy(name);
        ensure!(policy.access(Caller::Schedule, production) == Access::Allow, "Denied: the policy of environment \"{name}\" does not let schedule send requests");
    }
    let plan = approved_command_line_plan(&ws, &path, options.environment.as_deref())?;
    writeln!(out, "Run {path} with {}", options.environment.as_ref().map_or_else(|| "no environment".to_string(), |name| format!("environment {name}")))?;
    let mut context = SendContext::new(ws.clone(), Arc::new(|_| false));
    context.log = Some(Arc::new(RequestLog::open(&data_dir.join("monitor.sqlite"))?));
    context.caller_detail = Some("command line".into());
    context.checked_environment = plan.variables;
    let report = run_collection(&context, &path, &plan.requests, &options, Caller::Schedule, |event| {
        if let RunEvent::Done(result) = event {
            // A closed pipe must not end the run.
            let _ = print_result(out, result, options.iterations);
        }
    })?;
    save_report(&ws, &report)?;
    for (format, file) in reports {
        std::fs::write(&file, export_report(&report, format)?).with_context(|| format!("couldn't write the report {}", file.display()))?;
    }
    let summary = report.summary();
    writeln!(out, "{} passed, {} failed, {} errors, {} skipped; assertions: {} passed, {} failed ({})", summary.passed, summary.failed, summary.errors, summary.skipped, summary.tests_passed, summary.tests_failed, report.id)?;
    if let Some(why) = &report.stopped {
        writeln!(out, "{}", plain(why))?;
    }
    // Both in the same order, each without what there is none of.
    let paths = [report.unconfirmed_paths(), report.hook_write_paths(), report.waiting_paths(), report.left_out_paths()].into_iter().filter(|paths| !paths.is_empty());
    for (text, paths) in summary.needs_the_user.texts().into_iter().zip(paths) {
        writeln!(out, "{text}: {}", plain(&paths.join(", ")))?;
    }
    Ok(report)
}

fn hints(needs: NeedsTheUser) -> String {
    let hints = [(needs.captures, CONFIRM_HINT), (needs.hook_writes, HOOK_WRITE_HINT), (needs.waiting_hooks, WAITING_HOOK_HINT), (needs.left_out_by_hooks, LEFT_OUT_HINT)];
    hints.into_iter().filter(|(count, _)| *count > 0).map(|(_, hint)| hint).collect::<Vec<_>>().join("\n")
}

/// Returns the exit code. `args` is what follows `run` on the command line. `default_workspace`: the project open in the
/// app; `None` = several are, so the arguments have to name one.
pub fn run_from_command_line(args: &[String], default_workspace: Option<&Path>, data_dir: &Path, out: &mut dyn Write, errors: &mut dyn Write) -> i32 {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return if writeln!(out, "{USAGE}").is_ok() { 0 } else { 2 };
    }
    let (code, message) = match run(args, default_workspace, data_dir, out) {
        // Before the failures: the value that is missing may well be their cause.
        Ok(report) if !report.summary().needs_the_user.is_nothing() => (NEEDS_THE_USER, Some(hints(report.summary().needs_the_user))),
        Ok(report) if report.is_success() => (0, None),
        Ok(report) => (1, report.results.iter().filter_map(|r| r.error.clone()).find(|error| error.starts_with("Denied:"))),
        Err(error) => (2, Some(format!("{error:#}"))),
    };
    if let Some(message) = message {
        // With nowhere left to print, the exit code still tells.
        let _ = writeln!(errors, "{message}");
        if message.starts_with("Denied: the policy") {
            let _ = writeln!(errors, "{POLICY_HINT}");
        }
    }
    code
}
