//! Retention (age and size), "Clear log", and the dashboard metric samples. All writes run on
//! the writer thread, in order with the appends; these calls wait, so use a background thread.

use crate::agent_activity_log::drop_oldest;
use crate::project_ref::ProjectKey;
use crate::request_log_project_migration::adopt_samples;
use crate::request_log_schema::{from_db, to_db};
use crate::request_log_store::RequestLog;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};

/// One dashboard point: time, x label, y value.
pub type MetricSample = (u64, String, f64);

/// Bytes of pages in use (free pages do not count: they are given back afterwards).
fn used_bytes(connection: &Connection) -> rusqlite::Result<u64> {
    let pragma = |name: &str| connection.query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, i64>(0));
    Ok(from_db((pragma("page_count")? - pragma("freelist_count")?).saturating_mul(pragma("page_size")?)))
}

/// Gives free pages back to the file system and empties the write-ahead file.
fn shrink(connection: &Connection) -> rusqlite::Result<()> {
    let mut vacuum = connection.prepare("PRAGMA incremental_vacuum")?;
    // Each step frees one page, so the statement has to be read to the end.
    let mut steps = vacuum.query([])?;
    while steps.next()?.is_some() {}
    // A reader may keep the checkpoint from finishing; a later one completes it.
    connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

fn prune_on(connection: &Connection, cutoff_ms: u64, max_bytes: u64) -> Result<u64> {
    let mut deleted = connection.execute("DELETE FROM request_log WHERE at_ms < ?1", [to_db(cutoff_ms)])? as u64;
    connection.execute("DELETE FROM metric_sample WHERE at_ms < ?1", [to_db(cutoff_ms)])?;
    connection.execute("DELETE FROM agent_activity WHERE at_ms < ?1", [to_db(cutoff_ms)])?;
    loop {
        let used = used_bytes(connection)?;
        let count = |table: &str| connection.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0)).map(from_db);
        let (rows, calls) = (count("request_log")?, count("agent_activity")?);
        if used <= max_bytes || rows + calls == 0 {
            break;
        }
        if calls > 0 {
            // Both tables give the same part of what they hold, so neither can push the other one out.
            drop_oldest(connection, (used - max_bytes) as f64 / used as f64 / 2.)?;
        }
        if rows == 0 {
            continue;
        }
        // Half of the proportional share, so uneven row sizes do not delete far more than needed.
        let share = u128::from(rows) * u128::from(used - max_bytes) / u128::from(used) / 2;
        let batch = u64::try_from(share).unwrap_or(rows).clamp(1, rows);
        deleted += connection.execute(
            "DELETE FROM request_log WHERE id IN (SELECT id FROM request_log ORDER BY at_ms, id LIMIT ?1)",
            [to_db(batch)],
        )? as u64;
    }
    shrink(connection)?;
    Ok(deleted)
}

impl RequestLog {
    /// Deletes rows (samples and agent activity too) older than `max_age_ms`, then the oldest rows until the database
    /// is at most `max_bytes`. Returns the number of log rows deleted.
    pub fn prune(&self, max_age_ms: u64, max_bytes: u64) -> Result<u64> {
        let cutoff = crate::app_paths::now_ms().saturating_sub(max_age_ms);
        self.on_writer(move |connection| prune_on(connection, cutoff, max_bytes).context("couldn't prune the request log"))
    }

    /// Removes every log row. Dashboard samples and the agent activity stay.
    pub fn clear(&self) -> Result<()> {
        self.on_writer(|connection| {
            connection
                .execute("DELETE FROM request_log", [])
                .and_then(|_| shrink(connection))
                .context("couldn't clear the request log")
        })
    }

    /// Points of `panel` in `project`. Its points from before projects were recorded become the project's, too.
    pub fn add_samples(&self, project: &ProjectKey, panel: &str, samples: &[MetricSample]) -> Result<()> {
        ensure!(samples.iter().all(|(_, _, y)| y.is_finite()), "metric values must be finite numbers");
        let (project, panel, samples) = (project.clone(), panel.to_string(), samples.to_vec());
        self.on_writer(move |connection| {
            let transaction = connection.unchecked_transaction()?;
            adopt_samples(&transaction, &project, &panel)?;
            {
                let mut insert = transaction.prepare("INSERT INTO metric_sample (project, panel, at_ms, x, y) VALUES (?1, ?2, ?3, ?4, ?5)")?;
                for (at_ms, x, y) in &samples {
                    insert.execute(params![project.as_str(), panel, to_db(*at_ms), x, y])?;
                }
            }
            transaction.commit().context("couldn't write metric samples")
        })
    }

    /// The panel has another name now.
    pub(crate) fn move_samples(&self, project: &ProjectKey, from: &str, to: &str) -> Result<()> {
        let (project, from, to) = (project.clone(), from.to_string(), to.to_string());
        self.on_writer(move |connection| {
            connection.execute("UPDATE metric_sample SET panel = ?3 WHERE project = ?1 AND panel = ?2", params![project.as_str(), from, to]).map(drop).context("couldn't move the points")
        })
    }

    /// The user looks at `panel` in `project`: its points from before projects were recorded are the project's from now on,
    /// so the chart goes on. Not for agents, which may name a panel as they like.
    pub fn take_over_old_samples(&self, project: &ProjectKey, panel: &str) -> Result<()> {
        let waiting: bool = self.reader()?.query_row("SELECT EXISTS (SELECT 1 FROM metric_sample WHERE project = '' AND panel = ?1)", [panel], |row| row.get(0))?;
        if !waiting {
            return Ok(());
        }
        let (project, panel) = (project.clone(), panel.to_string());
        self.on_writer(move |connection| adopt_samples(connection, &project, &panel).map(drop).context("couldn't take over the old points"))
    }

    /// Samples of one panel within `[from_ms, to_ms]`, oldest first.
    pub fn samples(&self, project: &ProjectKey, panel: &str, from_ms: u64, to_ms: u64) -> Result<Vec<MetricSample>> {
        let connection = self.reader()?;
        let mut statement = connection
            .prepare("SELECT at_ms, x, y FROM metric_sample WHERE project = ?1 AND panel = ?2 AND at_ms BETWEEN ?3 AND ?4 ORDER BY at_ms, rowid")?;
        let rows = statement.query_map(params![project.as_str(), panel, to_db(from_ms), to_db(to_ms)], |row| {
            Ok((from_db(row.get(0)?), row.get(1)?, row.get(2)?))
        })?;
        rows.collect::<rusqlite::Result<_>>().context("couldn't read metric samples")
    }

    /// The points of the panel's newest refresh, in the order they were extracted.
    pub fn latest_samples(&self, project: &ProjectKey, panel: &str) -> Result<Vec<MetricSample>> {
        let newest: Option<i64> = self.reader()?.query_row("SELECT MAX(at_ms) FROM metric_sample WHERE project = ?1 AND panel = ?2", [project.as_str(), panel], |row| row.get(0))?;
        match newest {
            Some(at) => self.samples(project, panel, from_db(at), from_db(at)),
            None => Ok(Vec::new()),
        }
    }

    /// The newest `limit` points of the panel, oldest first.
    pub fn recent_samples(&self, project: &ProjectKey, panel: &str, limit: u32) -> Result<Vec<MetricSample>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT at_ms, x, y FROM metric_sample WHERE project = ?1 AND panel = ?2 ORDER BY at_ms DESC, rowid DESC LIMIT ?3")?;
        let rows = statement.query_map(params![project.as_str(), panel, limit], |row| Ok((from_db(row.get(0)?), row.get(1)?, row.get(2)?)))?;
        let mut samples = rows.collect::<rusqlite::Result<Vec<MetricSample>>>().context("couldn't read metric samples")?;
        samples.reverse();
        Ok(samples)
    }
}

