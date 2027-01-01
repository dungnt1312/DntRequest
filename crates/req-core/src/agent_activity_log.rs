//! The agent activity log: one row per tool call of the chat or an MCP agent, in the file of the request log.
//! It is there for the user: no tool, command line option or workspace file reads, changes or clears it (an
//! agent must not learn what other agents did, nor what was refused). What a row may hold is decided in
//! `agent_call_recorder`; this file only stores and reads.

use crate::agent_call_trail::SentRows;
use crate::project_ref::ProjectKey;
use crate::request_log_filter::of_project;
use crate::request_log_schema::{from_db, to_db};
use crate::request_log_store::RequestLog;
use anyhow::{Context, Result};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

pub(crate) const ACTIVITY_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS agent_activity (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    caller TEXT NOT NULL,
    client TEXT,
    session TEXT,
    journal TEXT,
    turn INTEGER,
    tool TEXT NOT NULL,
    tool_group TEXT NOT NULL,
    target TEXT,
    item TEXT,
    outcome TEXT NOT NULL,
    reason TEXT,
    asked TEXT,
    summary TEXT,
    log_id INTEGER,
    run_id TEXT,
    project TEXT
);
CREATE INDEX IF NOT EXISTS agent_activity_at ON agent_activity (at_ms);
";

/// Group of the tools of external MCP servers.
pub const EXTERNAL_GROUP: &str = "External";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityRow {
    pub id: i64,
    /// `None` = from before projects were recorded, or refused because no open project was named (reason `project`).
    pub project: Option<ProjectKey>,
    pub at_ms: u64,
    pub duration_ms: u64,
    /// `chat` | `mcp`; `by_setting` = no call: things that took effect without a yes
    pub caller: String,
    /// What an MCP client calls itself.
    pub client: Option<String>,
    pub session: Option<String>,
    /// The change journal and the turn in it that can take the change back, while the app runs. For the chat
    /// every call has them: calls of one turn belong together.
    pub journal: Option<String>,
    pub turn: Option<u64>,
    pub tool: String,
    /// `Read` | `Write` | `Send` | `Delete` | `External`
    pub group: String,
    /// Names of what the call was about, to be read.
    pub target: Option<String>,
    /// The same as a path to open: an item, or the collection of an environment or panel.
    pub item: Option<String>,
    /// `done` | `proposed` | `refused` | `failed`
    pub outcome: String,
    /// Why it was refused: `permission` | `policy` | `blocked_host` | `secret_in_arguments` | `locked` |
    /// `secrets_unreadable` | `changed` | `user_denied` | `timed_out` | `project` | `environment`
    pub reason: Option<String>,
    /// The user's answer when there was a question: `allowed` | `denied` | `timed_out`; `by_setting` when the
    /// setting "Agent approvals" answered it (`approvals_let_through`)
    pub asked: Option<String>,
    /// What a write changes, one `Label: text` per line, a warning with `! ` in front (`action_summary`); of
    /// other tools a count. No secret and no value of a header, body or field.
    pub summary: Option<String>,
    /// The request log row of the (first) send, which may be gone by now.
    pub log_id: Option<i64>,
    pub run_id: Option<String>,
}

const COLUMNS: &str = "at_ms, duration_ms, caller, client, session, journal, turn, tool, tool_group, target, item, outcome, reason, asked, summary, log_id, run_id, project";

fn read_row(row: &Row) -> rusqlite::Result<ActivityRow> {
    Ok(ActivityRow {
        id: row.get(0)?,
        at_ms: from_db(row.get(1)?),
        duration_ms: from_db(row.get(2)?),
        caller: row.get(3)?,
        client: row.get(4)?,
        session: row.get(5)?,
        journal: row.get(6)?,
        turn: row.get::<_, Option<i64>>(7)?.map(from_db),
        tool: row.get(8)?,
        group: row.get(9)?,
        target: row.get(10)?,
        item: row.get(11)?,
        outcome: row.get(12)?,
        reason: row.get(13)?,
        asked: row.get(14)?,
        summary: row.get(15)?,
        log_id: row.get(16)?,
        run_id: row.get(17)?,
        project: row.get::<_, Option<String>>(18)?.map(ProjectKey::stored),
    })
}

fn insert(connection: &Connection, row: &ActivityRow, sent: &SentRows) -> rusqlite::Result<usize> {
    let marks = vec!["?"; COLUMNS.split(',').count()].join(", ");
    connection.prepare_cached(&format!("INSERT INTO agent_activity ({COLUMNS}) VALUES ({marks})"))?.execute(params![
        to_db(row.at_ms),
        to_db(row.duration_ms),
        row.caller,
        row.client,
        row.session,
        row.journal,
        row.turn.map(to_db),
        row.tool,
        row.group,
        row.target,
        row.item,
        row.outcome,
        row.reason,
        row.asked,
        row.summary,
        // The sends of the call were queued before this row, so by now they have theirs.
        sent.first(),
        row.run_id,
        row.project.as_ref().map(ProjectKey::as_str),
    ])
}

/// An empty list means "any"; both times are inclusive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityFilter {
    /// `None` = every project.
    pub project: Option<ProjectKey>,
    /// With `project`: also the rows from before projects were recorded.
    pub with_unassigned: bool,
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
    pub callers: Vec<String>,
    pub groups: Vec<String>,
    pub outcomes: Vec<String>,
}

impl ActivityFilter {
    fn where_clause(&self) -> (String, Vec<Value>) {
        let (mut sql, mut values) = (String::from(" WHERE 1"), Vec::new());
        if let Some(project) = &self.project {
            let (condition, value) = of_project(project, self.with_unassigned);
            sql.push_str(&format!(" AND {condition}"));
            values.push(value);
        }
        for (condition, at) in [("at_ms >= ?", self.from_ms), ("at_ms <= ?", self.to_ms)] {
            if let Some(at) = at {
                sql.push_str(&format!(" AND {condition}"));
                values.push(Value::Integer(to_db(at)));
            }
        }
        for (column, wanted) in [("caller", &self.callers), ("tool_group", &self.groups), ("outcome", &self.outcomes)] {
            if !wanted.is_empty() {
                sql.push_str(&format!(" AND {column} IN ({})", vec!["?"; wanted.len()].join(", ")));
                values.extend(wanted.iter().cloned().map(Value::Text));
            }
        }
        (sql, values)
    }
}

/// The oldest rows, as `share` of all; at least one while there is any.
pub(crate) fn drop_oldest(connection: &Connection, share: f64) -> rusqlite::Result<()> {
    let rows: i64 = connection.query_row("SELECT COUNT(*) FROM agent_activity", [], |row| row.get(0))?;
    let batch = ((rows as f64 * share) as i64).max(1);
    connection.execute("DELETE FROM agent_activity WHERE id IN (SELECT id FROM agent_activity ORDER BY at_ms, id LIMIT ?1)", [batch]).map(drop)
}

impl RequestLog {
    /// Queues the row behind the sends of its call.
    pub(crate) fn append_activity(&self, row: ActivityRow, sent: SentRows) {
        self.append_job(move |connection| insert(connection, &row, &sent).is_ok());
    }

    /// Newest first.
    pub fn agent_activity(&self, filter: &ActivityFilter, limit: u32) -> Result<Vec<ActivityRow>> {
        let (clause, mut values) = filter.where_clause();
        values.push(Value::Integer(limit.into()));
        let connection = self.reader()?;
        let mut statement = connection.prepare(&format!("SELECT id, {COLUMNS} FROM agent_activity{clause} ORDER BY at_ms DESC, id DESC LIMIT ?"))?;
        let rows = statement.query_map(params_from_iter(values), read_row)?;
        rows.collect::<rusqlite::Result<_>>().context("couldn't read the agent activity")
    }

    pub fn count_agent_activity(&self, filter: &ActivityFilter) -> Result<u64> {
        let (clause, values) = filter.where_clause();
        let count = self.reader()?.query_row(&format!("SELECT COUNT(*) FROM agent_activity{clause}"), params_from_iter(values), |row| row.get(0));
        count.map(from_db).context("couldn't count the agent activity")
    }

    /// The tool call that led to a request log row: directly, or as part of a run.
    pub fn activity_of_send(&self, log_id: i64, run_id: Option<&str>) -> Result<Option<ActivityRow>> {
        let connection = self.reader()?;
        let sql = format!("SELECT id, {COLUMNS} FROM agent_activity WHERE log_id = ?1 OR run_id = ?2 ORDER BY id LIMIT 1");
        connection.query_row(&sql, params![log_id, run_id], read_row).optional().context("couldn't read the agent activity")
    }

    /// The user ticked "Also clear agent activity".
    pub fn clear_agent_activity(&self) -> Result<()> {
        self.on_writer(|connection| connection.execute("DELETE FROM agent_activity", []).map(drop).context("couldn't clear the agent activity"))
    }
}
