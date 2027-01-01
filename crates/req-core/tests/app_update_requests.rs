//! The question to GitHub against a local server: when nothing is sent, what is sent, and answers that are refused.

mod app_update_common;

use app_update_common::*;
use req_core::app_update_check::{MAX_RELEASE_LIST_BYTES, UpdateCheck, check_for_update};
use req_core::app_update_source::UpdateServers;
use req_core::app_update_state::{CheckRequest, UpdateState};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const LIST: &str = "/repos/someone/DntRequest/releases";

fn state() -> UpdateState {
    UpdateState { source: SOURCE.into(), ..UpdateState::default() }
}

fn request() -> CheckRequest {
    state().check_request(false, 1, "0.3.0").unwrap()
}

/// What the app does with its settings: ask when they give a request, else nothing.
fn check(server: &Server, state: &UpdateState, manual: bool) -> Option<UpdateCheck> {
    let request = state.check_request(manual, u64::MAX, "0.3.0")?;
    Some(check_for_update(&UpdateServers::for_tests(&server.base, &server.base), &request, "0.3.0").unwrap().0)
}

fn refused(reply: Reply) -> (String, Server) {
    let server = Server::start();
    server.set(LIST, reply);
    let err = check_for_update(&UpdateServers::for_tests(&server.base, &server.base), &request(), "0.3.0").unwrap_err();
    (format!("{err:#}"), server)
}

#[test]
fn switched_off_or_without_a_source_nothing_is_sent() {
    let server = Server::start();
    server.set(LIST, Reply::Text(200, b"[]".to_vec()));

    let off = UpdateState { auto_check: false, ..state() };
    assert_eq!(check(&server, &off, false), None);
    for source in ["", "  ", "owner", "https://evil.test/a/b", "a/../b"] {
        let mut without = state();
        without.set_source(source.into());
        assert_eq!((check(&server, &without, false), check(&server, &without, true)), (None, None), "{source:?}");
    }
    assert_eq!(server.requests(), 0);

    // The same server is asked once each by "Check now" and by the automatic check that is on.
    assert_eq!(check(&server, &off, true), Some(UpdateCheck::UpToDate));
    assert_eq!(check(&server, &state(), false), Some(UpdateCheck::UpToDate));
    assert_eq!(server.requests(), 2);
}

#[test]
fn a_request_says_nothing_about_the_user_or_the_machine() {
    let release = Release::start(&Arc::new(vec![1; 10]), vec![]);
    let (found, _) = check_for_update(&release.servers(), &request(), "0.3.0").unwrap();
    let UpdateCheck::Available(info) = found else { panic!("{found:?}") };
    // The page is built from the source and the tag, whatever `html_url` said.
    assert_eq!(info.notes_url, format!("https://github.com/{SOURCE}/releases/tag/{TAG}"));
    let seen = release.github.seen.lock().unwrap();
    assert_eq!(seen[0].path, format!("{LIST}?per_page=30"));
    let mut names: Vec<_> = seen[0].headers.iter().map(|(name, _)| name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["accept", "host", "user-agent"]);
    assert_eq!(seen[0].header("user-agent"), Some("ReqStudio-updater"));
}

#[test]
fn the_etag_of_an_up_to_date_answer_is_sent_back() {
    let server = Server::start();
    server.set(LIST, Reply::Tagged("\"abc\"", b"[]".to_vec()));
    let servers = UpdateServers::for_tests(&server.base, &server.base);
    let (found, etag) = check_for_update(&servers, &request(), "0.3.0").unwrap();
    assert_eq!((found, etag.as_deref()), (UpdateCheck::UpToDate, Some("\"abc\"")));
    let mut known = state();
    known.remember_etag("0.3.0", etag);
    let (found, etag) = check_for_update(&servers, &known.check_request(false, 1, "0.3.0").unwrap(), "0.3.0").unwrap();
    assert_eq!((found, etag.as_deref()), (UpdateCheck::UpToDate, Some("\"abc\"")));
    assert_eq!(server.seen.lock().unwrap()[1].header("if-none-match"), Some("\"abc\""));
}

#[test]
fn a_newer_release_is_not_hidden_by_its_etag() {
    let release = Release::start(&Arc::new(vec![1; 10]), vec![]);
    let list = serde_json::json!([{ "tag_name": "v0.4.0" }]).to_string();
    release.github.set(LIST, Reply::Tagged("\"new\"", list.into_bytes()));
    let (found, etag) = check_for_update(&release.servers(), &request(), "0.3.0").unwrap();
    assert!(matches!(found, UpdateCheck::NotInstallable { .. }));
    assert_eq!(etag, None);
}

#[test]
fn a_release_list_over_the_limit_is_not_read_to_the_end() {
    let (text, server) = refused(Reply::Endless);
    assert!(text.contains("larger than"), "{text}");
    // Some more is on the way in buffers of the connection.
    let sent = server.sent.load(Ordering::Relaxed);
    assert!(sent < MAX_RELEASE_LIST_BYTES + 16 * 1024 * 1024, "{sent}");

    // With its length announced it is not read at all.
    let (text, _) = refused(Reply::Text(200, vec![b' '; MAX_RELEASE_LIST_BYTES as usize + 1]));
    assert!(text.contains("larger than"), "{text}");
}

#[test]
fn a_list_that_never_ends_in_time_is_given_up() {
    let started = Instant::now();
    refused(Reply::Drip);
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
}

#[test]
fn errors_redirects_and_other_content_are_refused() {
    let other = Server::start();
    assert!(refused(Reply::Redirect(format!("{}/list", other.base))).0.contains("renamed or moved"));
    assert_eq!(other.requests(), 0);
    assert!(refused(Reply::Text(403, b"{}".to_vec())).0.contains("403"));
    assert!(refused(Reply::Text(200, br#"{"message":"x"}"#.to_vec())).0.contains("invalid format"));
}
