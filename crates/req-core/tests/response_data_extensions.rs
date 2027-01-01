//! What the sender records about an answer, against a real local server: redirect chain, sizes,
//! timing, cookies and large bodies on disk.

use flate2::Compression;
use flate2::write::GzEncoder;
use req_core::http_request_sender::{RedirectHop, ResponseData, resolve_request, send_request};
use req_core::request_model::RequestDoc;
use req_core::response_body_reader::{SPILL_BYTES, remove_stale_body_files};
use req_core::set_cookie_header::parse_set_cookie;
use req_core::variable_substitution::VarMap;
use std::io::Write;
use std::time::Duration;

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn large_body() -> Vec<u8> {
    (0..SPILL_BYTES + 700_000).map(|i| b'a' + (i % 26) as u8).collect()
}

fn server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
            let _ = match request.url() {
                "/a" => request.respond(tiny_http::Response::empty(302).with_header(header("Location", "/b"))),
                "/b" => request.respond(tiny_http::Response::empty(301).with_header(header("Location", "/c"))),
                "/gzip" => request.respond(tiny_http::Response::from_data(gzip(&[b'x'; 5000])).with_header(header("Content-Encoding", "gzip"))),
                "/empty-gzip" => request.respond(tiny_http::Response::empty(204).with_header(header("Content-Encoding", "gzip"))),
                "/large" => request.respond(tiny_http::Response::from_data(large_body())),
                "/large-gzip" => request.respond(tiny_http::Response::from_data(gzip(&large_body())).with_header(header("Content-Encoding", "gzip"))),
                _ => request.respond(
                    tiny_http::Response::from_string("done")
                        .with_header(header("Set-Cookie", "sid=abc123; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=60"))
                        .with_header(header("Set-Cookie", "theme=\"dark\"; Domain=example.test")),
                ),
            };
        }
    });
    base
}

fn get(url: String) -> ResponseData {
    let doc = RequestDoc { method: "GET".into(), url, ..Default::default() };
    send_request(&resolve_request(&doc, &VarMap::new()).unwrap(), Duration::from_secs(20)).unwrap()
}

#[test]
fn redirect_chain_version_timing_and_cookies() {
    let base = server();
    let response = get(format!("{base}/a"));
    assert_eq!(response.status, 200);
    assert_eq!(response.redirects, [RedirectHop { status: 302, url: format!("{base}/a") }, RedirectHop { status: 301, url: format!("{base}/b") }]);
    assert_eq!(response.final_url, format!("{base}/c"));
    assert_eq!(response.http_version, "HTTP/1.1");
    assert!(response.ttfb_ms <= response.elapsed_ms);
    assert!(response.header_bytes > 0);
    assert_eq!(response.wire_bytes, None);

    let cookies: Vec<_> = response.header_values("set-cookie").filter_map(parse_set_cookie).collect();
    assert_eq!(cookies.len(), 2);
    assert_eq!((cookies[0].name.as_str(), cookies[0].value.as_str()), ("sid", "abc123"));
    assert!(cookies[0].http_only && cookies[0].secure);
    assert_eq!((cookies[0].same_site.as_deref(), cookies[0].max_age.as_deref(), cookies[0].path.as_deref()), (Some("Lax"), Some("60"), Some("/")));
    assert_eq!((cookies[1].value.as_str(), cookies[1].domain.as_deref()), ("dark", Some("example.test")));
    assert_eq!(parse_set_cookie("novalue"), None);
}

#[test]
fn gzip_reports_both_sizes() {
    let base = server();
    let response = get(format!("{base}/gzip"));
    assert_eq!(response.body, vec![b'x'; 5000]);
    assert_eq!(response.body_len(), 5000);
    assert_eq!(response.wire_bytes, Some(gzip(&[b'x'; 5000]).len()));
    let empty = get(format!("{base}/empty-gzip"));
    assert_eq!((empty.status, empty.body_len(), empty.wire_bytes), (204, 0, None));
}

#[test]
fn large_body_goes_to_a_file_that_dies_with_the_response() {
    let base = server();
    for url in ["large", "large-gzip"] {
        let response = get(format!("{base}/{url}"));
        let file = response.file.as_ref().expect("spilled").path.clone();
        assert_eq!(response.body.len(), SPILL_BYTES);
        assert_eq!(response.body_len(), large_body().len());
        assert_eq!(response.full_body().unwrap().as_ref(), large_body());
        assert_eq!(response.head_text().map(|text| text.len()), Some(SPILL_BYTES));
        let copy = response.clone();
        drop(response);
        assert!(file.is_file(), "still in use by the copy");
        drop(copy);
        assert!(!file.exists(), "{url}");
    }
}

#[test]
fn start_up_deletes_left_behind_bodies_but_not_the_ones_in_use() {
    let response = get(format!("{}/large", server()));
    let file = response.file.as_ref().expect("spilled").path.clone();
    let left_behind = file.with_file_name(format!("left-behind-{}.body", std::process::id()));
    std::fs::write(&left_behind, "raw").unwrap();
    remove_stale_body_files();
    assert!(!left_behind.exists());
    assert_eq!(response.full_body().unwrap().as_ref(), large_body());
    let saved = std::env::temp_dir().join(format!("req-studio-saved-{}.bin", std::process::id()));
    response.save_to(&saved).unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), large_body());
    std::fs::remove_file(saved).unwrap();
}
