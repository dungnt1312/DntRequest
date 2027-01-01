//! Request log retention (age, size, clear) and the dashboard metric samples.

mod request_log_common;

use req_core::app_paths::now_ms;
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_record::LogRecord;
use request_log_common::{new_log, record};

const HOUR: u64 = 3_600_000;

fn project() -> ProjectKey {
    ProjectKey::of_dir(std::path::Path::new("C:/work"))
}

#[test]
fn prune_by_age_removes_only_old_rows_and_samples() {
    let (log, _dir) = new_log();
    let now = now_ms();
    for age in [50 * HOUR, 30 * HOUR, HOUR, 0] {
        log.append(record(now - age));
    }
    log.add_samples(&project(), "p", &[(now - 50 * HOUR, "old".into(), 1.0), (now, "new".into(), 2.0)]).unwrap();
    assert_eq!(log.prune(24 * HOUR, u64::MAX).unwrap(), 2);
    assert_eq!(log.count(&LogFilter::default()).unwrap(), 2);
    assert_eq!(log.samples(&project(), "p", 0, u64::MAX).unwrap(), [(now, "new".to_string(), 2.0)]);
}

#[test]
fn prune_by_size_removes_the_oldest_until_the_file_fits() {
    let (log, dir) = new_log();
    let now = now_ms();
    for index in 0..200 {
        log.append(LogRecord { response_body: Some("y".repeat(20_000)), ..record(now - 1_000 + index) });
    }
    log.flush();
    let limit = 1024 * 1024;
    let deleted = log.prune(HOUR, limit).unwrap();
    let left = log.count(&LogFilter::default()).unwrap();
    assert_eq!(deleted + left, 200);
    assert!((20..=52).contains(&left), "about 1 MB of 20 KB rows should stay, got {left}");
    assert!(std::fs::metadata(dir.db()).unwrap().len() <= limit);
    let oldest = log.query(&LogFilter::default(), 1, left as u32 - 1).unwrap();
    assert_eq!(oldest[0].at_ms, now - 1_000 + deleted, "the oldest rows went first");
    // A limit below the empty database clears the rows and stops.
    assert_eq!(log.prune(HOUR, 0).unwrap(), left);
}

#[test]
fn clear_removes_rows_after_queued_appends_and_keeps_samples() {
    let (log, _dir) = new_log();
    log.append(record(1));
    log.add_samples(&project(), "p", &[(1, "a".into(), 1.0)]).unwrap();
    log.clear().unwrap();
    assert_eq!(log.count(&LogFilter::default()).unwrap(), 0);
    assert_eq!(log.samples(&project(), "p", 0, 10).unwrap().len(), 1);
}

#[test]
fn samples_are_per_panel_in_time_order() {
    let (log, _dir) = new_log();
    log.add_samples(&project(), "orders", &[(30, "c".into(), 3.0), (10, "a".into(), 1.5), (20, "b".into(), -2.0)]).unwrap();
    log.add_samples(&project(), "other", &[(20, "z".into(), 9.0)]).unwrap();
    assert_eq!(log.samples(&project(), "orders", 10, 20).unwrap(), [(10, "a".to_string(), 1.5), (20, "b".to_string(), -2.0)]);
    assert!(log.samples(&project(), "missing", 0, 100).unwrap().is_empty());
    assert!(log.add_samples(&project(), "orders", &[(40, "n".into(), f64::NAN)]).is_err());
}
