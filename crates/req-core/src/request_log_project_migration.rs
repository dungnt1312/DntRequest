//! Brings a log from before projects were recorded up to date: every table that is read per project gets a
//! `project`, and every row and id stays. Old rows of `request_log` and `agent_activity` have none (`NULL`); old points and
//! metrics have an empty one: points until the first project that shows them takes them over (`adopt_samples`), metrics for good.

use crate::project_ref::ProjectKey;
use rusqlite::{Connection, Transaction, TransactionBehavior};

/// Holds every column the filters and statistics read, so they never touch the body pages.
pub(crate) const STATS_INDEX: &str = "request_log_stats_by_project";

/// An older version of the app makes the first one again; it would only cost space.
const OLD_INDEXES: [&str; 2] = ["request_log_stats", "metric_sample_panel"];

fn has_column(connection: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    connection.query_row("SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2", [table, column], |row| row.get(0))
}

fn has_index(connection: &Connection, name: &str) -> rusqlite::Result<bool> {
    connection.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1", [name], |row| row.get(0))
}

fn is_current(connection: &Connection) -> rusqlite::Result<bool> {
    for table in ["agent_activity", "metric_sample", "value_metric"] {
        if !has_column(connection, table, "project")? {
            return Ok(false);
        }
    }
    for name in OLD_INDEXES {
        if has_index(connection, name)? {
            return Ok(false);
        }
    }
    Ok(has_index(connection, STATS_INDEX)? && has_index(connection, "metric_sample_project")?)
}

/// `request_log` itself has its column by now. All or nothing: after an error the old tables are as they were.
pub(crate) fn add_projects(connection: &Connection) -> rusqlite::Result<()> {
    if is_current(connection)? {
        return Ok(());
    }
    // Locked before looking again: the command line runner may be doing the same right now.
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    if !has_column(&transaction, "agent_activity", "project")? {
        transaction.execute_batch("ALTER TABLE agent_activity ADD COLUMN project TEXT;")?;
    }
    if !has_column(&transaction, "metric_sample", "project")? {
        transaction.execute_batch("ALTER TABLE metric_sample ADD COLUMN project TEXT NOT NULL DEFAULT '';")?;
    }
    if !has_column(&transaction, "value_metric", "project")? {
        // A new table, because what is unique changes. The ids are copied: `value_reading.metric` points at them.
        transaction.execute_batch(
            "CREATE TABLE value_metric_by_project (
                id INTEGER PRIMARY KEY,
                request TEXT NOT NULL,
                environment TEXT NOT NULL,
                source TEXT NOT NULL,
                path TEXT NOT NULL,
                backfilled INTEGER NOT NULL DEFAULT 0,
                project TEXT NOT NULL DEFAULT '',
                UNIQUE (project, request, environment, source, path)
            );
            INSERT INTO value_metric_by_project (id, request, environment, source, path, backfilled)
                SELECT id, request, environment, source, path, backfilled FROM value_metric;
            DROP TABLE value_metric;
            ALTER TABLE value_metric_by_project RENAME TO value_metric;",
        )?;
    }
    for name in OLD_INDEXES {
        transaction.execute_batch(&format!("DROP INDEX IF EXISTS {name};"))?;
    }
    transaction.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS {STATS_INDEX} ON request_log
            (at_ms, outcome, caller, duration_ms, status, method, collection, item_path, url, project);
         CREATE INDEX IF NOT EXISTS metric_sample_project ON metric_sample (project, panel, at_ms);"
    ))?;
    transaction.commit()
}

/// The old points of `panel` belong to `project` from now on. Returns how many there were.
pub(crate) fn adopt_samples(connection: &Connection, project: &ProjectKey, panel: &str) -> rusqlite::Result<usize> {
    connection.prepare_cached("UPDATE metric_sample SET project = ?1 WHERE project = '' AND panel = ?2")?.execute([project.as_str(), panel])
}

#[cfg(test)]
#[path = "request_log_query_plan_tests.rs"]
mod query_plan_tests;
