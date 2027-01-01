//! A run report as a file for other programs: JSON, or JUnit XML as CI servers read it (one test case
//! per sent request). Reports are masked before they get here.

use crate::dynamic_values::iso_timestamp;
use crate::run_report::{RunOutcome, RunReport, RunResult};
use anyhow::Result;
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportFormat {
    Json,
    Junit,
}

impl ReportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Junit => "xml",
        }
    }
}

pub fn export_report(report: &RunReport, format: ReportFormat) -> Result<String> {
    Ok(match format {
        ReportFormat::Json => {
            let mut value = serde_json::to_value(report)?;
            value["summary"] = json!(report.summary());
            serde_json::to_string_pretty(&value)?
        }
        ReportFormat::Junit => junit(report),
    })
}

/// For an attribute or a text; characters XML 1.0 cannot hold are dropped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

fn failure_text(result: &RunResult) -> String {
    let failed = result.tests.iter().filter(|t| !t.passed).map(|t| match (&t.error, &t.actual) {
        (Some(error), _) => format!("{}: {error}", t.name),
        (None, Some(actual)) => format!("{}: got {actual}", t.name),
        (None, None) => format!("{}: no such value", t.name),
    });
    result.error.iter().cloned().chain(failed).collect::<Vec<_>>().join("\n")
}

/// What went another way than written without being a failure.
fn warnings(result: &RunResult) -> String {
    let lines: Vec<&str> = result.note.as_deref().into_iter().chain(result.captures.iter().filter_map(|c| c.warning.as_deref())).collect();
    if lines.is_empty() { String::new() } else { format!("      <system-out>{}</system-out>\n", escape(&format!("Warning: {}", lines.join("\n")))) }
}

fn test_case(report: &RunReport, result: &RunResult) -> String {
    let name = if report.iterations > 1 { format!("{} (iteration {})", result.path, result.iteration) } else { result.path.clone() };
    let open = format!("    <testcase name=\"{}\" classname=\"{}\" time=\"{}\"", escape(&name), escape(&report.target), seconds(result.duration_ms));
    let (why, notes) = (escape(&failure_text(result)), warnings(result));
    match result.outcome {
        RunOutcome::Passed if notes.is_empty() => format!("{open}/>\n"),
        RunOutcome::Passed => format!("{open}>\n{notes}    </testcase>\n"),
        RunOutcome::Skipped => format!("{open}>\n      <skipped message=\"{why}\"/>\n    </testcase>\n"),
        RunOutcome::Failed => format!("{open}>\n      <failure message=\"{why}\" type=\"assertion\">{} {}</failure>\n{notes}    </testcase>\n", escape(&result.method), escape(&result.url)),
        RunOutcome::Error => format!("{open}>\n      <error message=\"{why}\" type=\"send\">{} {}</error>\n    </testcase>\n", escape(&result.method), escape(&result.url)),
    }
}

fn junit(report: &RunReport) -> String {
    let summary = report.summary();
    let counts = format!(
        "tests=\"{}\" failures=\"{}\" errors=\"{}\" skipped=\"{}\" time=\"{}\"",
        report.results.len(),
        summary.failed,
        summary.errors,
        summary.skipped,
        seconds(report.finished_ms.saturating_sub(report.started_ms))
    );
    // The schema wants no fraction and no zone.
    let started = iso_timestamp(report.started_ms);
    let cases: String = report.results.iter().map(|result| test_case(report, result)).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites {counts}>\n  <testsuite name=\"{}\" timestamp=\"{}\" {counts}>\n{cases}  </testsuite>\n</testsuites>\n",
        escape(&report.target),
        &started[..19]
    )
}
