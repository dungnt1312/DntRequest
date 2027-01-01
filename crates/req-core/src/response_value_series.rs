//! The values of a panel put into time buckets: for the card, the agents' tool and the reports.

use crate::dashboard_panel_store::{Panel, PanelRef, list_panels};
use crate::name_match::same_name;
use crate::project_ref::ProjectKey;
use crate::request_log_filter::LogFilter;
use crate::request_log_store::RequestLog;
use crate::response_value_reading::{MetricKey, Reading};
use crate::response_value_rule::{Aggregate, ValueRule};
use crate::response_value_store::{backfill, readings};
use crate::value_panel_approvals::panel_waits;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};

pub use crate::dashboard_panel_store::MAX_VALUE_PANELS;
pub use crate::response_value_store::{StoredAnswer, latest_stored_answer};

const MINUTE_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValuePoint {
    /// Start of the bucket, a multiple of its size.
    pub at_ms: u64,
    pub y: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValueSeries {
    pub step_ms: u64,
    /// Buckets with a value, oldest first.
    pub points: Vec<ValuePoint>,
    /// Answers read within the range, those without a value and hidden ones included.
    pub responses: u64,
    pub missing: u64,
    pub hidden: u64,
    /// The first answer that was read, whatever the range.
    pub since_ms: Option<u64>,
    /// The user has not confirmed the panel: nothing is collected or read for it.
    pub waiting: bool,
}

impl ValueSeries {
    pub fn latest(&self) -> Option<f64> {
        self.points.last().map(|p| p.y)
    }

    /// The newest bucket against the one before it that has a value.
    pub fn change(&self) -> Option<f64> {
        let [.., before, last] = &self.points[..] else { return None };
        Some(last.y - before.y)
    }
}

fn combine(aggregate: Aggregate, values: &[f64]) -> f64 {
    match aggregate {
        Aggregate::Last => values.last().copied().unwrap_or(f64::NAN),
        Aggregate::Avg => values.iter().map(|v| v / values.len() as f64).sum(),
        Aggregate::Min => values.iter().copied().fold(f64::INFINITY, f64::min),
        Aggregate::Max => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        Aggregate::Sum => values.iter().sum(),
    }
}

fn bucketed(rule: &ValueRule, readings: Vec<(u64, Reading)>, step_ms: u64) -> ValueSeries {
    let mut series = ValueSeries { step_ms, responses: readings.len() as u64, ..Default::default() };
    let mut groups: Vec<(u64, Vec<f64>)> = Vec::new();
    for (at_ms, reading) in readings {
        match reading {
            Reading::Missing => series.missing += 1,
            Reading::Hidden => series.hidden += 1,
            Reading::Number(number) => {
                let start = at_ms / step_ms * step_ms;
                match groups.last_mut().filter(|(at, _)| *at == start) {
                    Some((_, values)) => values.push(number),
                    None => groups.push((start, vec![number])),
                }
            }
        }
    }
    // A sum may leave the range of a float.
    series.points = groups.into_iter().map(|(at_ms, values)| ValuePoint { at_ms, y: combine(rule.aggregate, &values) }).filter(|p| p.y.is_finite()).collect();
    series
}

/// Width of the panel's buckets.
pub fn step_of(rule: &ValueRule, default_step_ms: u64) -> u64 {
    rule.bucket_minutes.map_or(default_step_ms, |minutes| u64::from(minutes) * MINUTE_MS).max(1)
}

/// For agents: only what the project itself sent. Blocks, the first time for as long as reading the stored answers takes.
pub fn panel_series(ws: &Workspace, log: &RequestLog, id: &PanelRef, panel: &Panel, window: (u64, u64), default_step_ms: u64) -> Result<ValueSeries> {
    series(ws, log, id, panel, false, window, default_step_ms)
}

/// For the user, with the values from before projects were recorded, whichever project they are of.
pub fn panel_series_of_user(ws: &Workspace, log: &RequestLog, id: &PanelRef, panel: &Panel, window: (u64, u64), default_step_ms: u64) -> Result<ValueSeries> {
    series(ws, log, id, panel, true, window, default_step_ms)
}

fn series(ws: &Workspace, log: &RequestLog, id: &PanelRef, panel: &Panel, with_unassigned: bool, window: (u64, u64), default_step_ms: u64) -> Result<ValueSeries> {
    let rule = panel.response_value.as_ref().with_context(|| format!("{} is not a value panel", id.key()))?;
    if panel_waits(ws, id, panel)? {
        return Ok(ValueSeries { step_ms: step_of(rule, default_step_ms), waiting: true, ..Default::default() });
    }
    let environment = panel.environment.as_deref();
    backfill(ws, log, &panel.request, environment, rule)?;
    let key = MetricKey::new(ProjectKey::of(ws), &panel.request, environment, rule);
    let (found, since_ms) = readings(log, &key, with_unassigned, window.0, window.1)?;
    Ok(ValueSeries { since_ms, ..bucketed(rule, found, step_of(rule, default_step_ms)) })
}

/// A value panel in a report.
pub struct ValueReport {
    pub panel: Panel,
    pub rule: ValueRule,
    pub series: ValueSeries,
}

/// For the user's reports. Every confirmed value panel of the filter's collection and request over its time range. The other filters
/// (caller, status, text) are about log rows and do not apply.
pub fn value_reports(ws: &Workspace, log: &RequestLog, filter: &LogFilter, default_step_ms: u64) -> Result<Vec<ValueReport>> {
    ensure!(default_step_ms > 0, "the bucket width must be greater than 0");
    log.flush();
    let window = (filter.from_ms.unwrap_or(0), filter.to_ms.unwrap_or(u64::MAX));
    let mut reports = Vec::new();
    for (id, panel) in list_panels(ws)? {
        let Ok(panel) = panel else { continue };
        let Some(rule) = panel.response_value.clone() else { continue };
        let wanted = filter.collection.as_ref().is_none_or(|c| same_name(c, &id.collection)) && filter.item_path.as_ref().is_none_or(|p| same_name(p, &panel.request));
        if wanted {
            let series = panel_series_of_user(ws, log, &id, &panel, window, default_step_ms)?;
            if !series.waiting {
                reports.push(ValueReport { panel, rule, series });
            }
        }
    }
    Ok(reports)
}
