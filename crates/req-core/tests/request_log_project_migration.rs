//! A log made before projects were recorded is taken over in place: nothing is lost, ids stay.

mod request_log_common;

use req_core::agent_activity_log::ActivityFilter;
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use request_log_common::{TempDir, record};
use rusqlite::Connection;
use std::path::Path;

/// The file as the version before made it, written out here so that it stays what it was.
const OLD_SCHEMA: &str = "
PRAGMA auto_vacuum = INCREMENTAL;
CREATE TABLE request_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, caller TEXT NOT NULL, caller_detail TEXT, collection TEXT,
    item_path TEXT, environment TEXT, method TEXT NOT NULL, url TEXT NOT NULL, host TEXT NOT NULL, status INTEGER,
    outcome TEXT NOT NULL, error TEXT, duration_ms INTEGER NOT NULL, request_bytes INTEGER NOT NULL, response_bytes INTEGER NOT NULL,
    body_truncated INTEGER NOT NULL, request_headers TEXT NOT NULL, response_headers TEXT NOT NULL, request_body TEXT, response_body TEXT
);
CREATE INDEX request_log_at ON request_log (at_ms);
CREATE INDEX request_log_item ON request_log (collection, item_path);
CREATE INDEX request_log_caller ON request_log (caller);
CREATE INDEX request_log_stats ON request_log (at_ms, outcome, caller, duration_ms, status, method, collection, item_path, url);
CREATE TABLE metric_sample (panel TEXT NOT NULL, at_ms INTEGER NOT NULL, x TEXT NOT NULL, y REAL NOT NULL);
CREATE INDEX metric_sample_panel ON metric_sample (panel, at_ms);
CREATE TABLE value_metric (
    id INTEGER PRIMARY KEY, request TEXT NOT NULL, environment TEXT NOT NULL, source TEXT NOT NULL, path TEXT NOT NULL,
    backfilled INTEGER NOT NULL DEFAULT 0, UNIQUE (request, environment, source, path)
);
CREATE TABLE value_reading (
    metric INTEGER NOT NULL, log_id INTEGER NOT NULL, at_ms INTEGER NOT NULL, y REAL, hidden INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (log_id, metric)
) WITHOUT ROWID;
CREATE INDEX value_reading_metric ON value_reading (metric, at_ms, log_id, y, hidden);
CREATE TRIGGER value_reading_follows_log AFTER DELETE ON request_log BEGIN DELETE FROM value_reading WHERE log_id = OLD.id; END;
CREATE TABLE agent_activity (
    id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL, caller TEXT NOT NULL, client TEXT,
    session TEXT, journal TEXT, turn INTEGER, tool TEXT NOT NULL, tool_group TEXT NOT NULL, target TEXT, item TEXT,
    outcome TEXT NOT NULL, reason TEXT, asked TEXT, summary TEXT, log_id INTEGER, run_id TEXT
);
CREATE INDEX agent_activity_at ON agent_activity (at_ms);
ALTER TABLE request_log ADD COLUMN run_id TEXT;
ALTER TABLE request_log ADD COLUMN tests_passed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE request_log ADD COLUMN tests_failed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE request_log ADD COLUMN tests TEXT;
ALTER TABLE request_log ADD COLUMN captures TEXT;
CREATE INDEX request_log_run ON request_log (run_id, at_ms) WHERE run_id IS NOT NULL;
INSERT INTO request_log (id, at_ms, caller, collection, item_path, method, url, host, status, outcome, duration_ms, request_bytes,
    response_bytes, body_truncated, request_headers, response_headers, response_body, run_id, tests_passed)
VALUES (7, 5, 'user', 'shop', 'shop/orders', 'GET', 'https://api.test/a', 'api.test', 200, 'ok', 12, 0, 9, 0, '[]', '[]', '{\"n\": 1}', 'run-1', 2),
       (9, 6, 'mcp', 'shop', 'shop/orders', 'GET', 'https://api.test/b', 'api.test', 500, 'http_error', 40, 0, 2, 0, '[]', '[]', NULL, NULL, 0);
INSERT INTO metric_sample VALUES ('shop/orders', 5, 'mon', 3.5);
INSERT INTO value_metric VALUES (4, 'shop/orders', '', 'body', '$.n', 1), (11, 'shop/orders', 'dev', 'body', '$.n', 0);
INSERT INTO value_reading VALUES (4, 7, 5, 1.0, 0), (11, 7, 5, 1.0, 0), (4, 9, 6, NULL, 1);
INSERT INTO agent_activity (id, at_ms, duration_ms, caller, tool, tool_group, outcome) VALUES (3, 6, 1, 'mcp', 'send_request', 'Send', 'done');
";

fn old_log() -> TempDir {
    let dir = TempDir::new();
    Connection::open(dir.db()).unwrap().execute_batch(OLD_SCHEMA).unwrap();
    dir
}

/// Every row of `table` as text, and what the schema says.
fn dump(file: &Path, sql: &str) -> Vec<String> {
    let connection = Connection::open(file).unwrap();
    let mut statement = connection.prepare(sql).unwrap();
    let columns = statement.column_count();
    let rows = statement.query_map([], |row| (0..columns).map(|at| Ok(format!("{:?}", row.get_ref(at)?))).collect::<rusqlite::Result<Vec<_>>>());
    rows.unwrap().map(|row| row.unwrap().join("|")).collect()
}

const EVERYTHING: [&str; 6] = [
    "SELECT * FROM request_log ORDER BY id",
    "SELECT * FROM metric_sample ORDER BY rowid",
    "SELECT * FROM value_metric ORDER BY id",
    "SELECT * FROM value_reading ORDER BY log_id, metric",
    "SELECT * FROM agent_activity ORDER BY id",
    "SELECT type, name, sql FROM sqlite_master ORDER BY name",
];

#[test]
fn old_rows_survive_without_a_project() {
    let dir = old_log();
    let log = RequestLog::open(&dir.db()).unwrap();
    let rows = log.query(&LogFilter::default(), 10, 0).unwrap();
    assert_eq!(rows.iter().map(|row| (row.id, row.duration_ms, row.project.clone())).collect::<Vec<_>>(), [(9, 40, None), (7, 12, None)]);
    let detail = log.detail(7).unwrap().unwrap();
    assert_eq!((detail.response_body.as_deref(), detail.row.run_id.as_deref(), detail.row.tests_passed), (Some("{\"n\": 1}"), Some("run-1"), 2));
    let calls = log.agent_activity(&ActivityFilter::default(), 10).unwrap();
    assert_eq!(calls.iter().map(|row| (row.id, row.project.clone())).collect::<Vec<_>>(), [(3, None)]);

    let project = ProjectKey::of_dir(Path::new("C:/work/shop"));
    let (mine, strict) = (LogFilter::of_user(project.clone()), LogFilter { project: Some(project.clone()), ..Default::default() });
    assert_eq!((log.count(&mine).unwrap(), log.count(&strict).unwrap()), (2, 0));
    let calls = |with_unassigned| log.count_agent_activity(&ActivityFilter { project: Some(project.clone()), with_unassigned, ..Default::default() }).unwrap();
    assert_eq!((calls(true), calls(false)), (1, 0));
    // The next one has another id than any row before it.
    log.append(req_core::request_log_record::LogRecord { project: Some(project.clone()), ..record(10) });
    log.flush();
    assert_eq!((log.dropped(), log.query(&strict, 10, 0).unwrap()[0].id), (0, 10));
}

#[test]
fn readings_keep_their_metric_ids() {
    let dir = old_log();
    let before = dump(&dir.db(), EVERYTHING[3]);
    let log = RequestLog::open(&dir.db()).unwrap();
    assert_eq!(dump(&dir.db(), EVERYTHING[3]), before);
    let metrics = dump(&dir.db(), "SELECT id, environment, backfilled, project FROM value_metric ORDER BY id");
    assert_eq!(metrics.len(), 2);
    assert!(metrics[0].starts_with("Integer(4)|") && metrics[1].starts_with("Integer(11)|"), "{metrics:?}");
    // They still go with their log row.
    log.clear().unwrap();
    assert!(dump(&dir.db(), EVERYTHING[3]).is_empty());
}

#[test]
fn opening_twice_changes_nothing() {
    let dir = old_log();
    drop(RequestLog::open(&dir.db()).unwrap());
    let once: Vec<_> = EVERYTHING.iter().map(|sql| dump(&dir.db(), sql)).collect();
    drop(RequestLog::open(&dir.db()).unwrap());
    assert_eq!(EVERYTHING.iter().map(|sql| dump(&dir.db(), sql)).collect::<Vec<_>>(), once);
    // A version before this one makes its indexes again.
    Connection::open(dir.db()).unwrap().execute_batch("CREATE INDEX request_log_stats ON request_log (at_ms); CREATE INDEX metric_sample_panel ON metric_sample (panel);").unwrap();
    drop(RequestLog::open(&dir.db()).unwrap());
    assert_eq!(EVERYTHING.iter().map(|sql| dump(&dir.db(), sql)).collect::<Vec<_>>(), once);

    // An old file ends up like a new one.
    let new = TempDir::new();
    drop(RequestLog::open(&new.db()).unwrap());
    let indexes = "SELECT name FROM sqlite_master WHERE type != 'table' ORDER BY name";
    assert_eq!(dump(&dir.db(), indexes), dump(&new.db(), indexes));
}

#[test]
fn two_programs_may_open_an_old_log_at_once() {
    for _ in 0..5 {
        let dir = old_log();
        let file = dir.db();
        let opened: Vec<_> = (0..4).map(|_| file.clone()).map(|file| std::thread::spawn(move || RequestLog::open(&file).map(drop).map_err(|error| format!("{error:#}")))).collect();
        for result in opened {
            assert_eq!(result.join().unwrap(), Ok(()));
        }
        assert_eq!(dump(&dir.db(), EVERYTHING[2]).len(), 2);
    }
}

#[test]
fn a_failed_update_leaves_the_old_tables() {
    let dir = old_log();
    // The name the new table is made under is taken.
    Connection::open(dir.db()).unwrap().execute_batch("CREATE TABLE value_metric_by_project (x);").unwrap();
    let before: Vec<_> = EVERYTHING[1..5].iter().map(|sql| dump(&dir.db(), sql)).collect();
    assert!(RequestLog::open(&dir.db()).is_err());
    assert_eq!(EVERYTHING[1..5].iter().map(|sql| dump(&dir.db(), sql)).collect::<Vec<_>>(), before);
}
