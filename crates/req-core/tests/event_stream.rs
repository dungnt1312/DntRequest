//! Streamed answers against a real local server: events arrive while the answer runs, stopping is
//! a normal end, and the log row is one masked summary.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::caller_policy::Caller;
use req_core::event_stream_log::{MAX_KEPT_EVENTS, StreamWatch};
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Answers each connection with `head` (header lines), then lets `body` write.
fn server(head: &'static str, body: impl Fn(&mut TcpStream) + Send + 'static) -> (String, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0u8; 8192]);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\n{head}Connection: close\r\n\r\n");
            body(&mut stream);
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

fn doc() -> RequestDoc {
    RequestDoc { url: "{{base}}/events".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() }
}

fn context(fixture: &Fixture, watch: Option<StreamWatch>) -> SendContext {
    let mut context = SendContext::new(fixture.ws.clone(), Arc::new(|_| true));
    context.stream = watch;
    context
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn events_arrive_live_and_stopping_leaves_a_masked_summary() {
    let fixture = Fixture::new();
    let (base, port) = server("Content-Type: text/event-stream\r\n", |stream| {
        let _ = write!(stream, "event: hello\ndata: your key is {TOKEN}\n\n");
        let mut n = 0;
        while write!(stream, "data: tick {n} {TOKEN}\n\n").is_ok() {
            n += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    fixture.shop_dev(&base, port);
    let watch = StreamWatch::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut context = context(&fixture, Some(watch.clone()));
    context.cancel = Some(cancel.clone());
    // The time limit covers the way to the answer, not a stream the user is watching.
    context.timeout = Duration::from_millis(400);
    let started = Instant::now();
    let sending = std::thread::spawn(move || send_saved(&context, &path("shop/e"), &doc(), Some("dev"), Caller::User));
    wait_for("three events", || watch.log().total >= 3);
    assert_eq!(watch.log().status, Some(200));
    assert_eq!(watch.log().events[0].name, "hello");
    wait_for("the time limit to pass", || started.elapsed() > Duration::from_millis(700));
    assert!(!sending.is_finished());
    cancel.store(true, Ordering::Relaxed);
    let SendOutcome::Sent { response, record } = sending.join().unwrap() else { panic!("a stopped stream is an answer") };
    let totals = response.stream.unwrap();
    assert!(totals.events >= 3 && response.body_len() == totals.bytes);
    let body = record.response_body.clone().unwrap();
    assert!(body.contains("stopped by the user") && body.contains("[hello] your key is {{token}}") && body.contains("Last event:\n[message] tick"), "{body}");
    assert!(!format!("{record:?}").contains(TOKEN));
}

#[test]
fn only_the_last_events_are_kept_and_a_long_one_is_not_quoted() {
    let fixture = Fixture::new();
    let (base, port) = server("Content-Type: text/event-stream; charset=utf-8\r\n", |stream| {
        let mut text = format!("data: {}{TOKEN}\n\n", "x".repeat(5000));
        for n in 0..MAX_KEPT_EVENTS + 10 {
            text.push_str(&format!("data: {n}\n\n"));
        }
        let _ = stream.write_all(text.as_bytes());
    });
    fixture.shop_dev(&base, port);
    let watch = StreamWatch::default();
    let SendOutcome::Sent { record, .. } = send_saved(&context(&fixture, Some(watch.clone())), &path("shop/e"), &doc(), Some("dev"), Caller::User) else { panic!() };
    let log = watch.log();
    assert_eq!((log.total, log.events.len()), (MAX_KEPT_EVENTS + 11, MAX_KEPT_EVENTS));
    let body = record.response_body.unwrap();
    assert!(body.contains("ended by the server") && body.contains("bytes)") && !body.contains("xxx"), "{body}");
}

#[test]
fn other_answers_stream_only_when_asked_and_gzip_is_unpacked() {
    let fixture = Fixture::new();
    let (base, port) = server("Content-Type: application/x-ndjson\r\nContent-Encoding: gzip\r\n", |stream| {
        let mut packed = flate2::write::GzEncoder::new(stream, flate2::Compression::fast());
        let _ = packed.write_all(b"{\"a\":1}\n{\"a\":2}\n");
        let _ = packed.finish();
    });
    fixture.shop_dev(&base, port);
    let plain = StreamWatch::default();
    let SendOutcome::Sent { response, .. } = send_saved(&context(&fixture, Some(plain.clone())), &path("shop/e"), &doc(), Some("dev"), Caller::User) else { panic!() };
    assert_eq!((response.stream, response.body.as_slice(), plain.log().status), (None, &b"{\"a\":1}\n{\"a\":2}\n"[..], None));

    let watch = StreamWatch::new(true);
    let SendOutcome::Sent { .. } = send_saved(&context(&fixture, Some(watch.clone())), &path("shop/e"), &doc(), Some("dev"), Caller::User) else { panic!() };
    let lines: Vec<String> = watch.log().events.iter().map(|e| e.data.clone()).collect();
    assert_eq!(lines, ["{\"a\":1}", "{\"a\":2}"]);
}

#[test]
fn an_agent_never_gets_an_open_stream() {
    let fixture = Fixture::new();
    let (base, port) = server("Content-Type: text/event-stream\r\n", |stream| while stream.write_all(b"data: x\n\n").is_ok() {
        std::thread::sleep(Duration::from_millis(20));
    });
    fixture.shop_dev(&base, port);
    let watch = StreamWatch::default();
    let mut context = context(&fixture, Some(watch.clone()));
    context.timeout = Duration::from_millis(400);
    let outcome = send_saved(&context, &path("shop/e"), &doc(), Some("dev"), Caller::Chat);
    assert!(matches!(&outcome, SendOutcome::Failed { error, .. } if error.contains("Timed out")), "{outcome:?}");
    assert_eq!(watch.log().total, 0);
}
