//! Self-update settings: default source, timing of the checks, the remembered ETag and dismissed versions.

use req_core::app_update_state::{CHECK_EVERY_MS, DEFAULT_UPDATE_SOURCE, RETRY_AFTER_ERROR_MS, UpdateState};

fn with_source() -> UpdateState {
    UpdateState { source: "someone/DntRequest".into(), ..UpdateState::default() }
}

#[test]
fn default_source_counts_until_the_user_stored_one() {
    use std::io::{Error, ErrorKind};
    let load = |file: Result<&str, ErrorKind>| UpdateState::from_file(file.map(|s| s.as_bytes().to_vec()).map_err(Error::from), DEFAULT_UPDATE_SOURCE);
    assert_eq!(req_core::app_update_source::parse_source(DEFAULT_UPDATE_SOURCE).unwrap(), DEFAULT_UPDATE_SOURCE);
    assert_eq!(load(Err(ErrorKind::NotFound)).source, DEFAULT_UPDATE_SOURCE);
    let old = load(Ok(r#"{"auto_check":false,"last_check_ms":7}"#));
    assert_eq!((old.source.as_str(), old.auto_check, old.last_check_ms), (DEFAULT_UPDATE_SOURCE, false, 7));
    assert_eq!(load(Ok(r#"{"source":"other/app"}"#)).source, "other/app");

    // Cleared by the user: off, also after the next save and start.
    let mut state = load(Err(ErrorKind::NotFound));
    state.set_source(String::new());
    let cleared = load(Ok(&serde_json::to_string(&state).unwrap()));
    assert!(cleared.source.is_empty() && !cleared.auto_check_due(u64::MAX));
    // What cannot be read may have said "off".
    for file in [Err(ErrorKind::PermissionDenied), Ok(""), Ok("{\"source\":"), Ok("[]"), Ok(r#"{"source":null}"#), Ok(r#"{"source":"","auto_check":3}"#)] {
        assert!(load(file).source.is_empty(), "{file:?}");
    }
}

#[test]
fn another_source_starts_afresh() {
    let mut state = UpdateState { auto_check: false, last_check_ms: 9, dismissed_version: Some("1.0.0".into()), etag: Some("x".into()), ..with_source() };
    state.set_source("someone/DntRequest".into());
    assert_eq!(state.last_check_ms, 9);
    state.set_source("other/app".into());
    assert_eq!(state, UpdateState { source: "other/app".into(), auto_check: false, ..UpdateState::default() });
}

#[test]
fn failed_check_is_retried_after_fifteen_minutes() {
    let now = 10 * CHECK_EVERY_MS;
    let mut ok = with_source();
    ok.mark_checked(now, true);
    assert_eq!(ok.last_check_ms, now);
    assert!(!ok.auto_check_due(now + CHECK_EVERY_MS - 1));

    let mut failed = with_source();
    failed.mark_checked(now, false);
    assert!(!failed.auto_check_due(now + RETRY_AFTER_ERROR_MS - 1));
    assert!(failed.auto_check_due(now + RETRY_AFTER_ERROR_MS));
    // Early in the epoch the stamp never becomes 0 ("never checked").
    let mut early = with_source();
    early.mark_checked(5, false);
    assert!(early.last_check_ms >= 1);
}

#[test]
fn auto_check_every_six_hours_unless_off() {
    let state = UpdateState { last_check_ms: 1_000, ..with_source() };
    assert!(state.auto_check);
    assert!(!state.auto_check_due(1_000 + CHECK_EVERY_MS - 1));
    assert!(state.auto_check_due(1_000 + CHECK_EVERY_MS));
    assert!(with_source().auto_check_due(5));
    let off = UpdateState { auto_check: false, ..with_source() };
    assert!(!off.auto_check_due(u64::MAX));

    let dismissed = UpdateState { dismissed_version: Some("0.3.0".into()), ..with_source() };
    assert!(dismissed.is_dismissed("0.3.0"));
    assert!(!dismissed.is_dismissed("0.3.1"));
    // A state file from before the switch existed still defaults to "on".
    let old: UpdateState = serde_json::from_str(r#"{"last_check_ms":7}"#).unwrap();
    assert!(old.auto_check);
}

#[test]
fn etag_only_trusted_for_the_app_version_that_stored_it() {
    let mut state = with_source();
    assert_eq!(state.etag_for("0.2.0"), None);
    state.remember_etag("0.2.0", Some("\"abc\"".into()));
    assert_eq!(state.etag_for("0.2.0"), Some("\"abc\""));
    assert_eq!(state.etag_for("0.1.0"), None);
    state.remember_etag("0.2.0", None);
    assert_eq!(state.etag_for("0.2.0"), None);
    // Old state files without the new fields still load.
    let old: UpdateState = serde_json::from_str(r#"{"last_check_ms":7}"#).unwrap();
    assert_eq!((old.etag, old.last_manual_check_ms), (None, 0));
}

#[test]
fn manual_check_needs_a_minute_between_checks() {
    use req_core::app_update_state::MANUAL_CHECK_MIN_GAP_MS;
    let mut state = with_source();
    assert_eq!(state.manual_check_wait_ms(5), 0);
    state.last_manual_check_ms = 100_000;
    assert_eq!(state.manual_check_wait_ms(100_000), MANUAL_CHECK_MIN_GAP_MS);
    assert_eq!(state.manual_check_wait_ms(100_000 + 45_000), 15_000);
    assert_eq!(state.manual_check_wait_ms(100_000 + MANUAL_CHECK_MIN_GAP_MS), 0);
    assert_eq!(state.manual_check_wait_ms(50_000), MANUAL_CHECK_MIN_GAP_MS); // clock went backwards
}
