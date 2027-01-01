//! Compressed answers against a real local server: what the app says it accepts it also unpacks, for
//! every reader of a body, and a small answer that unpacks to a huge one stops at the size limit.

mod common;

use common::{Fixture, path, run};
use req_core::caller_policy::Caller;
use req_core::event_stream_log::StreamWatch;
use req_core::http_request_sender::{ResponseData, resolve_request, send_request};
use req_core::request_model::RequestDoc;
use req_core::response_body_reader::SPILL_BYTES;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::variable_substitution::VarMap;
use serde_json::json;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const JSON: &str = "{\"brotli\": true, \"name\": \"ada\"}";
const EVENTS: &str = "data: one\n\ndata: two\n\n";

fn brotli(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = brotli::CompressorWriter::new(Vec::new(), 64 * 1024, 5, 22);
    encoder.write_all(bytes).unwrap();
    encoder.into_inner()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn large_body() -> Vec<u8> {
    (0..SPILL_BYTES + 700_000).map(|i| b'a' + (i % 26) as u8).collect()
}

/// More than the 50 MB an answer may have.
fn bomb() -> Vec<u8> {
    vec![0; 60 * 1024 * 1024]
}

/// Answers by path; keeps each `Accept-Encoding` it got.
fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let accepted = Arc::new(Mutex::new(Vec::new()));
    let seen = accepted.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            seen.lock().unwrap().extend(request.headers().iter().filter(|h| h.field.equiv("Accept-Encoding")).map(|h| h.value.to_string()));
            let (coding, kind, body) = match request.url() {
                "/json" => ("BR", "application/json", brotli(JSON.as_bytes())),
                "/empty" => ("br", "application/json", Vec::new()),
                "/large" => ("br", "text/plain", brotli(&large_body())),
                "/broken" => ("br", "text/plain", brotli(&large_body())[..20].to_vec()),
                "/events" => ("br", "text/event-stream", brotli(EVENTS.as_bytes())),
                "/bomb-br" => ("br", "text/plain", brotli(&bomb())),
                _ => ("gzip", "text/plain", gzip(&bomb())),
            };
            assert!(body.len() < 1024 * 1024, "small on the wire");
            let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
            let _ = request.respond(tiny_http::Response::from_data(body).with_header(header("Content-Encoding", coding)).with_header(header("Content-Type", kind)));
        }
    });
    (base, accepted)
}

fn get(url: String) -> anyhow::Result<ResponseData> {
    let doc = RequestDoc { method: "GET".into(), url, ..Default::default() };
    send_request(&resolve_request(&doc, &VarMap::new()).unwrap(), Duration::from_secs(60))
}

#[test]
fn an_agent_reads_a_brotli_answer() {
    let (base, accepted) = server();
    let fixture = Fixture::new();
    let answer = run(&fixture.context(Caller::Mcp), "send_request", json!({"request": {"url": format!("{base}/json")}}));
    assert_eq!((&answer["body"], &answer["binary"], &answer["size_bytes"]), (&json!(JSON), &json!(null), &json!(JSON.len())), "{answer}");
    assert_eq!(*accepted.lock().unwrap(), ["gzip, br"], "only what the app can unpack");
}

#[test]
fn brotli_reports_both_sizes_and_large_bodies_go_to_disk() {
    let (base, _) = server();
    let small = get(format!("{base}/json")).unwrap();
    assert_eq!((small.body.as_slice(), small.wire_bytes), (JSON.as_bytes(), Some(brotli(JSON.as_bytes()).len())));
    let empty = get(format!("{base}/empty")).unwrap();
    assert_eq!((empty.body_len(), empty.wire_bytes), (0, None));
    let large = get(format!("{base}/large")).unwrap();
    assert!(large.file.is_some());
    assert_eq!(large.full_body().unwrap().as_ref(), large_body());
    let broken = get(format!("{base}/broken")).unwrap_err().to_string();
    assert!(broken.contains("error while reading the response"), "{broken}");
}

#[test]
fn a_decompression_bomb_stops_at_the_size_limit() {
    let (base, _) = server();
    for url in ["bomb-br", "bomb-gzip"] {
        let error = get(format!("{base}/{url}")).unwrap_err().to_string();
        assert!(error.contains("response too large (over 50 MB)"), "{url}: {error}");
    }
}

#[test]
fn a_brotli_event_stream_is_read_as_events() {
    let (base, _) = server();
    let fixture = Fixture::new();
    let watch = StreamWatch::default();
    let mut context = SendContext::new(fixture.ws.clone(), Arc::new(|_| true));
    context.stream = Some(watch.clone());
    let doc = RequestDoc { url: format!("{base}/events"), ..Default::default() };
    let SendOutcome::Sent { .. } = send_saved(&context, &path("shop/e"), &doc, None, Caller::User) else { panic!() };
    let events: Vec<String> = watch.log().events.iter().map(|event| event.data.clone()).collect();
    assert_eq!(events, ["one", "two"]);
}
