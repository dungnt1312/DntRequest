//! Which log rows a query or statistic looks at, and how that becomes a SQL `WHERE` clause.
//! Values always travel as parameters, never inside the SQL text.

use crate::project_ref::ProjectKey;
use crate::request_log_project_migration::STATS_INDEX;
use crate::request_log_schema::to_db;
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

/// Every field is optional; an empty list means "any". `from_ms` and `to_ms` are both inclusive.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogFilter {
    /// `None` = every project. Never read from the arguments of a tool.
    #[serde(skip)]
    pub project: Option<ProjectKey>,
    /// With `project`: also the rows from before projects were recorded. For the user only.
    #[serde(skip)]
    pub with_unassigned: bool,
    /// Leaves out what may depend on a secret a hook has read: see `request_log_for_agents`.
    #[serde(skip)]
    pub for_agents: bool,
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
    pub callers: Vec<String>,
    pub outcomes: Vec<String>,
    /// 2, 3, 4 or 5 for the `2xx`..`5xx` statuses.
    pub status_class: Option<u8>,
    pub collection: Option<String>,
    pub item_path: Option<String>,
    pub method: Option<String>,
    /// Found anywhere in the URL or the item path, ignoring ASCII case.
    pub text: Option<String>,
    /// Only the sends of one collection run.
    pub run_id: Option<String>,
}

/// A hook may have changed the method and the address of the others.
const WITHOUT_HOOKS: &str = "id NOT IN (SELECT id FROM request_log WHERE hook_count > 0)";

/// The condition on the `project` column.
pub(crate) fn of_project(project: &ProjectKey, with_unassigned: bool) -> (&'static str, Value) {
    (if with_unassigned { "(project = ? OR project IS NULL)" } else { "project = ?" }, Value::Text(project.as_str().to_string()))
}

impl LogFilter {
    /// What the user may see of `project`: its rows and those nobody knows the project of.
    pub fn of_user(project: ProjectKey) -> Self {
        Self { project: Some(project), with_unassigned: true, ..Self::default() }
    }

    /// How a request is called in the statistics: the item path, or for an unsaved one the URL without its query.
    pub(crate) fn name_sql(&self) -> String {
        const URL: &str = "CASE WHEN instr(url, '?') > 0 THEN substr(url, 1, instr(url, '?') - 1) ELSE url END";
        if self.for_agents { format!("COALESCE(item_path, CASE WHEN {WITHOUT_HOOKS} THEN {URL} ELSE '(unsaved request with hooks)' END)") } else { format!("COALESCE(item_path, {URL})") }
    }

    /// The method in the statistics.
    pub(crate) fn method_sql(&self) -> String {
        if self.for_agents { format!("CASE WHEN {WITHOUT_HOOKS} THEN method ELSE '(not shown: hooks)' END") } else { "method".into() }
    }

    /// `" WHERE ..."` (or `" WHERE 1"`) and its parameters, in placeholder order. To stand right behind the table's name.
    pub(crate) fn where_clause(&self) -> (String, Vec<Value>) {
        // In the table the project lies behind the bodies, so an index without it would have them read for every row.
        // A run is found by its own index and has few rows.
        let from_index = self.project.is_some() && self.run_id.is_none();
        let mut sql = if from_index { format!(" INDEXED BY {STATS_INDEX} WHERE 1") } else { String::from(" WHERE 1") };
        let mut values = Vec::new();
        let mut add = |condition: &str, new: Vec<Value>| {
            sql.push_str(" AND ");
            sql.push_str(condition);
            values.extend(new);
        };
        if let Some(project) = &self.project {
            let (condition, value) = of_project(project, self.with_unassigned);
            add(condition, vec![value]);
        }
        if self.for_agents {
            // Both lists come from small indexes of their own.
            add("id NOT IN (SELECT id FROM request_log WHERE parent_send_id IS NOT NULL)", Vec::new());
        }
        if let Some(from) = self.from_ms {
            add("at_ms >= ?", vec![Value::Integer(to_db(from))]);
        }
        if let Some(to) = self.to_ms {
            add("at_ms <= ?", vec![Value::Integer(to_db(to))]);
        }
        for (column, wanted) in [("caller", &self.callers), ("outcome", &self.outcomes)] {
            if !wanted.is_empty() {
                let marks = vec!["?"; wanted.len()].join(", ");
                add(&format!("{column} IN ({marks})"), wanted.iter().cloned().map(Value::Text).collect());
            }
        }
        if let Some(class) = self.status_class {
            let low = i64::from(class) * 100;
            add("status >= ? AND status < ?", vec![Value::Integer(low), Value::Integer(low + 100)]);
        }
        if let Some(collection) = &self.collection {
            add("collection = ?", vec![Value::Text(collection.clone())]);
        }
        if let Some(item_path) = &self.item_path {
            add("item_path = ?", vec![Value::Text(item_path.clone())]);
        }
        if let Some(run_id) = &self.run_id {
            add("run_id = ?", vec![Value::Text(run_id.clone())]);
        }
        if let Some(method) = &self.method {
            let of_method = if self.for_agents { format!(" AND {WITHOUT_HOOKS}") } else { String::new() };
            add(&format!("method = ? COLLATE NOCASE{of_method}"), vec![Value::Text(method.clone())]);
        }
        if let Some(text) = self.text.as_deref().filter(|t| !t.is_empty()) {
            let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            let pattern = Value::Text(format!("%{escaped}%"));
            let of_url = if self.for_agents { format!(" AND {WITHOUT_HOOKS}") } else { String::new() };
            add(&format!("((url LIKE ? ESCAPE '\\'{of_url}) OR item_path LIKE ? ESCAPE '\\')"), vec![pattern.clone(), pattern]);
        }
        (sql, values)
    }
}
