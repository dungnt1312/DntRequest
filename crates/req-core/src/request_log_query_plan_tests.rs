//! The statistics and the project filter read indexes only: a log may hold hundreds of megabytes of bodies.

use crate::project_ref::ProjectKey;
use crate::request_log_filter::LogFilter;
use crate::request_log_query::rows_sql;
use crate::request_log_schema::open_writer;
use crate::request_log_stats::{FAILED_SQL, SENT_SQL};
use rusqlite::types::Value;
use rusqlite::{Connection, params_from_iter};
use std::path::Path;

fn plan(connection: &Connection, sql: &str, values: Vec<Value>) -> Vec<String> {
    let mut statement = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    statement.query_map(params_from_iter(values), |row| row.get(3)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
}

fn with_filters(test: impl Fn(&Connection, &LogFilter)) {
    let connection = open_writer(Path::new(":memory:")).unwrap();
    let project = ProjectKey::of_dir(Path::new("C:/work/shop"));
    for with_unassigned in [true, false] {
        let of_project = LogFilter { project: Some(project.clone()), with_unassigned, ..Default::default() };
        let range = LogFilter { from_ms: Some(1), to_ms: Some(2), ..of_project.clone() };
        let narrow = LogFilter { callers: vec!["mcp".into()], outcomes: vec!["ok".into()], status_class: Some(2), method: Some("GET".into()), text: Some("a".into()), ..range.clone() };
        for filter in [of_project, range, narrow] {
            test(&connection, &filter);
            test(&connection, &LogFilter { for_agents: true, ..filter });
        }
    }
}

#[test]
fn the_statistics_never_read_the_table() {
    with_filters(|connection, filter| {
        let (clause, values) = filter.where_clause();
        let statistics = [
            format!("SELECT COUNT(*), TOTAL({FAILED_SQL}) FROM request_log{clause}"),
            format!("SELECT duration_ms FROM request_log{clause} AND {SENT_SQL} ORDER BY duration_ms"),
            format!("SELECT at_ms / 60000 AS slot, caller, COUNT(*) FROM request_log{clause} GROUP BY slot, caller"),
            format!("SELECT method, {} AS name, {FAILED_SQL}, duration_ms FROM request_log{clause} AND {SENT_SQL}", filter.name_sql()),
        ];
        for sql in statistics {
            let plan = plan(connection, &sql, values.clone());
            assert!(plan.iter().any(|step| step.contains("COVERING INDEX request_log_stats_by_project")), "{sql}: {plan:?}");
        }
    });
}

/// The bodies lie before `project` in a row, so looking for it in the table would read them.
#[test]
fn the_rows_on_screen_are_found_without_reading_the_others() {
    with_filters(|connection, filter| {
        let (clause, mut values) = filter.where_clause();
        values.extend([Value::Integer(200), Value::Integer(0)]);
        let plan = plan(connection, &rows_sql(&clause), values);
        assert!(plan.iter().any(|step| step.contains("COVERING INDEX request_log_stats_by_project")), "{plan:?}");
        assert!(plan.iter().filter(|step| step.contains("request_log") && !step.contains("COVERING")).all(|step| step.contains("PRIMARY KEY") || step.contains("rowid")), "{plan:?}");
    });
}
