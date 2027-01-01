//! What the Monitor view asks the request log for: the time range, the table filters and one
//! snapshot holding every number on screen. Everything here blocks, so it runs on the background
//! executor.

use super::monitor_range::Range;
use super::outcome_choice::OutcomeChoice;
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_query::LogRow;
use req_core::request_log_latency::{LatencyBucket, RequestLatency, latency_buckets, request_latency};
use req_core::request_log_stats::{Bucket, FailingRequest, Kpis, buckets, kpis, top_failing};
use req_core::request_log_store::RequestLog;
use req_core::scheduled_check_store::ScheduledCheck;

/// Rows loaded at first and per further page.
pub const PAGE_ROWS: u32 = 200;
const TOP_FAILING: u32 = 5;
/// Rows of "By request".
const SLOWEST: u32 = 200;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct TableFilters {
    /// Empty means every caller.
    pub callers: Vec<&'static str>,
    pub outcome: Option<OutcomeChoice>,
    pub collection: Option<String>,
    pub method: Option<String>,
    pub text: String,
    /// One collection run.
    pub run_id: Option<String>,
}

impl TableFilters {
    pub fn is_empty(&self) -> bool {
        *self == TableFilters::default()
    }

    /// `project`: `None` = every one. With one, rows of unknown project are listed too.
    pub fn log_filter(&self, project: Option<&ProjectKey>, from_ms: u64, to_ms: Option<u64>) -> LogFilter {
        let (outcomes, status_class) = match self.outcome {
            Some(OutcomeChoice::Outcome(outcome)) => (vec![outcome.to_string()], None),
            Some(OutcomeChoice::StatusClass(class)) => (Vec::new(), Some(class)),
            None => (Vec::new(), None),
        };
        LogFilter {
            from_ms: Some(from_ms),
            to_ms,
            callers: self.callers.iter().map(|c| c.to_string()).collect(),
            outcomes,
            status_class,
            collection: self.collection.clone(),
            item_path: None,
            method: self.method.clone(),
            run_id: self.run_id.clone(),
            text: Some(self.text.trim().to_string()).filter(|t| !t.is_empty()),
            ..project.cloned().map(LogFilter::of_user).unwrap_or_default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub kpis: Kpis,
    pub buckets: Vec<Bucket>,
    pub latency: Vec<LatencyBucket>,
    pub requests: Vec<RequestLatency>,
    pub top: Vec<FailingRequest>,
    /// Rows of the range that match the filters.
    pub total: u64,
    /// `None` when the table was not re-read.
    pub rows: Option<Vec<LogRow>>,
    pub checks: Vec<ScheduledCheck>,
}

/// `rows`: how many of the newest matching rows to read, `None` to leave the table as it is.
pub fn load(log: &RequestLog, project: Option<&ProjectKey>, range: Range, filters: &TableFilters, rows: Option<u32>, now: u64) -> anyhow::Result<Snapshot> {
    let (from, to) = range.window(now);
    let window = TableFilters::default().log_filter(project, from, Some(to));
    // A preset range stays open, so rows logged during this read show as well.
    let table = filters.log_filter(project, from, matches!(range, Range::Custom(..)).then_some(to));
    // Tiles, charts and "By request" are about what the table lists; the failing requests are a way into it.
    let shown = LogFilter { to_ms: Some(to), ..table.clone() };
    // Each read has its own connection, so they run side by side: the slowest one sets the time.
    std::thread::scope(|scope| {
        let numbers = scope.spawn(|| kpis(log, &shown));
        let bars = scope.spawn(|| buckets(log, &shown, range.bars().0));
        let failing = scope.spawn(|| top_failing(log, &window, TOP_FAILING));
        let latency = scope.spawn(|| latency_buckets(log, &shown, range.bars().0));
        let requests = scope.spawn(|| request_latency(log, &shown, SLOWEST));
        let total = log.count(&table)?;
        let rows = rows.map(|limit| log.query(&table, limit, 0)).transpose()?;
        let joined = "a log query thread panicked";
        Ok(Snapshot {
            kpis: numbers.join().map_err(|_| anyhow::anyhow!(joined))??,
            buckets: bars.join().map_err(|_| anyhow::anyhow!(joined))??,
            latency: latency.join().map_err(|_| anyhow::anyhow!(joined))??,
            requests: requests.join().map_err(|_| anyhow::anyhow!(joined))??,
            top: failing.join().map_err(|_| anyhow::anyhow!(joined))??,
            total,
            rows,
            checks: Vec::new(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{OutcomeChoice, Range, TableFilters, load};
    use req_core::project_ref::ProjectKey;
    use req_core::request_log_store::RequestLog;

    /// Run by hand against a seeded folder (see `req-core/tests/request_log_monitor_seed.rs`).
    #[test]
    #[ignore = "needs REQ_STUDIO_SEED_DIR with a seeded log"]
    fn time_a_whole_load() {
        let Some(dir) = std::env::var_os("REQ_STUDIO_SEED_DIR") else { return };
        let log = RequestLog::open(&std::path::Path::new(&dir).join("monitor.sqlite")).unwrap();
        for range in Range::ALL {
            let start = std::time::Instant::now();
            let snapshot = load(&log, None, range, &TableFilters::default(), Some(200), req_core::app_paths::now_ms()).unwrap();
            println!("{:>3} load {:>7.1} ms, {} rows", range.key(), start.elapsed().as_secs_f64() * 1000.0, snapshot.total);
        }
    }

    #[test]
    fn the_window_starts_on_a_bar_boundary_and_holds_every_bar() {
        let now = 1_000 * 3_600_000 + 1234;
        for range in Range::ALL {
            let (width, count) = range.bars();
            let from = range.from_ms(now);
            assert_eq!(from % width, 0);
            assert_eq!(now / width - from / width + 1, count);
        }
        assert_eq!(Range::from_key(Some("7d")), Range::Week);
        assert_eq!(Range::from_key(Some("nonsense")), Range::Day);
    }

    #[test]
    fn filters_become_a_log_filter() {
        let filters = TableFilters { callers: vec!["mcp"], outcome: Some(OutcomeChoice::StatusClass(4)), text: "  ".into(), ..Default::default() };
        let project = ProjectKey::of_dir(std::path::Path::new("C:/work/shop"));
        let of_project = filters.log_filter(Some(&project), 5, None);
        assert_eq!((of_project.project, of_project.with_unassigned), (Some(project), true));
        let filter = filters.log_filter(None, 5, None);
        assert_eq!((filter.project, filter.with_unassigned), (None, false));
        assert_eq!((filter.status_class, filter.text, filter.callers), (Some(4), None, vec!["mcp".to_string()]));
        assert!(TableFilters::default().is_empty() && !filters.is_empty());
    }
}
