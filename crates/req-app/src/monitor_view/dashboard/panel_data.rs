//! What the Dashboards tab reads in the background: every panel with the points to draw.

use super::super::monitor_range::Range;
use req_core::app_paths::now_ms;
use req_core::dashboard_panel_store::{ChartKind, Panel, PanelRef, list_panels};
use req_core::project_ref::ProjectKey;
use req_core::request_log_maintenance::MetricSample;
use req_core::request_log_store::RequestLog;
use req_core::item_path::ItemPath;
use req_core::response_value_series::{ValueSeries, panel_series_of_user};
use req_core::value_panel_approvals::{WaitingValuePanel, waiting_value_panel};
use req_core::workspace_store::Workspace;

/// Points of history a line of single values goes back.
const HISTORY: u32 = 100;

#[derive(Clone, PartialEq)]
pub struct CardData {
    pub id: PanelRef,
    pub panel: Result<Panel, String>,
    pub samples: Vec<MetricSample>,
    /// The samples are one value over time rather than one refresh.
    pub over_time: bool,
    /// Set for a value panel; the error is why its values cannot be read.
    pub values: Option<Result<ValueSeries, String>>,
    /// The value panel collects nothing until the user confirms this.
    pub waiting: Option<WaitingValuePanel>,
}

/// A line of a single value shows its history; everything else shows the latest refresh.
fn samples(ws: &Workspace, log: &RequestLog, id: &PanelRef, panel: &Panel) -> anyhow::Result<(Vec<MetricSample>, bool)> {
    let project = ProjectKey::of(ws);
    log.take_over_old_samples(&project, &id.key())?;
    let over_time = panel.chart == ChartKind::Line && panel.rule.value.is_some();
    let samples = if over_time { log.recent_samples(&project, &id.key(), HISTORY)? } else { log.latest_samples(&project, &id.key())? };
    Ok((samples, over_time))
}

fn values(ws: &Workspace, log: &RequestLog, id: &PanelRef, panel: &Panel, range: Range) -> Result<ValueSeries, String> {
    if !ItemPath::parse(&panel.request).is_ok_and(|path| ws.exists(&path)) {
        return Err(format!("{} no longer exists. Edit the panel to pick another request.", panel.request));
    }
    panel_series_of_user(ws, log, id, panel, range.window(now_ms()), range.bars().0).map_err(|err| format!("{err:#}"))
}

pub fn load(ws: &Workspace, log: &RequestLog, range: Range) -> anyhow::Result<Vec<CardData>> {
    log.flush();
    list_panels(ws)?
        .into_iter()
        .map(|(id, panel)| {
            let values = panel.as_ref().ok().filter(|p| p.response_value.is_some()).map(|panel| values(ws, log, &id, panel, range));
            let (samples, over_time) = match &panel {
                Ok(panel) if values.is_none() => samples(ws, log, &id, panel)?,
                _ => Default::default(),
            };
            let waits = values.as_ref().is_some_and(|v| v.as_ref().is_ok_and(|series| series.waiting));
            let waiting = if waits { waiting_value_panel(ws, &id)? } else { None };
            Ok(CardData { id, panel, samples, over_time, values, waiting })
        })
        .collect()
}
