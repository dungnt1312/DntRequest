//! `resolve_request` + `send_request` against a real local server that echoes what it received.

use req_core::http_request_sender::{ResponseData, resolve_request, send_request};
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::variable_substitution::VarMap;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Echo server: `{method, url, headers: [[name, value]], body}`. `/bin` answers non-UTF-8 bytes,
/// `/redirect` answers 302 to `/landed`.
fn echo_server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
            if request.url() == "/bin" {
                let _ = request.respond(tiny_http::Response::from_data(vec![0xff, 0xfe, 0x00]));
                continue;
            }
            if request.url() == "/redirect" {
                let _ = request.respond(tiny_http::Response::empty(302).with_header(header("Location", "/landed")));
                continue;
            }
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let headers: Vec<Value> =
                request.headers().iter().map(|h| json!([h.field.as_str().as_str().to_ascii_lowercase(), h.value.as_str()])).collect();
            let echo = json!({"method": request.method().as_str(), "url": request.url(), "headers": headers, "body": body});
            let response = tiny_http::Response::from_string(echo.to_string())
                .with_status_code(201)
                .with_header(header("Content-Type", "Application/JSON; charset=utf-8"))
                .with_header(header("X-Echo", "yes"));
            let _ = request.respond(response);
        }
    });
    base
}

fn doc(method: &str, url: String) -> RequestDoc {
    RequestDoc { method: method.into(), url, ..Default::default() }
}

fn run(doc: &RequestDoc, vars: &VarMap) -> Value {
    let response = send_request(&resolve_request(doc, vars).unwrap(), TIMEOUT).unwrap();
    serde_json::from_slice(&response.body).unwrap()
}

fn headers_named(echo: &Value, name: &str) -> Vec<String> {
    echo["headers"].as_array().unwrap().iter().filter(|h| h[0] == name).map(|h| h[1].as_str().unwrap().to_string()).collect()
}

fn off(key: &str, value: &str) -> KeyValue {
    KeyValue { enabled: false, ..KeyValue::new(key, value) }
}

#[test]
fn get_with_params_appends_encoded_query() {
    let base = echo_server();
    let mut d = doc("GET", format!("{base}/p"));
    d.params = vec![KeyValue::new("q", "a b"), off("skip", "1"), KeyValue::new("", "nokey"), KeyValue::new("s", "&=#+")];
    assert_eq!(run(&d, &VarMap::new())["url"], "/p?q=a%20b&s=%26%3D%23%2B");
    d.url = format!("{base}/p?x=1");
    d.params = vec![KeyValue::new("y", "2")];
    assert_eq!(run(&d, &VarMap::new())["url"], "/p?x=1&y=2");
}

#[test]
fn bearer_basic_apikey_auth_headers() {
    let base = echo_server();
    let mut d = doc("GET", base);
    d.headers = vec![KeyValue::new("authorization", "old"), off("X-Off", "1")];
    d.auth = AuthConfig::Bearer { token: "tok".into() };
    let echo = run(&d, &VarMap::new());
    assert_eq!(headers_named(&echo, "authorization"), ["Bearer tok"]);
    assert!(headers_named(&echo, "x-off").is_empty());
    d.auth = AuthConfig::Basic { username: "u".into(), password: "p".into() };
    assert_eq!(headers_named(&run(&d, &VarMap::new()), "authorization"), ["Basic dTpw"]);
    d.headers.clear();
    d.auth = AuthConfig::ApiKey { key: "X-Key".into(), value: "secret".into(), in_query: false };
    assert_eq!(headers_named(&run(&d, &VarMap::new()), "x-key"), ["secret"]);
}

#[test]
fn apikey_in_query() {
    let mut d = doc("GET", echo_server());
    d.auth = AuthConfig::ApiKey { key: "api key".into(), value: "v/1".into(), in_query: true };
    assert_eq!(run(&d, &VarMap::new())["url"], "/?api%20key=v%2F1");
}

#[test]
fn raw_body_sets_content_type_unless_header_present() {
    let mut d = doc("POST", echo_server());
    d.body = RequestBody::Raw { content_type: "application/json".into(), text: "{\"a\":1}".into() };
    let echo = run(&d, &VarMap::new());
    assert_eq!(headers_named(&echo, "content-type"), ["application/json"]);
    assert_eq!(echo["body"], "{\"a\":1}");
    d.headers = vec![KeyValue::new("content-TYPE", "text/x-mine")];
    assert_eq!(headers_named(&run(&d, &VarMap::new()), "content-type"), ["text/x-mine"]);
    d.headers = vec![off("Content-Type", "text/off")];
    assert_eq!(headers_named(&run(&d, &VarMap::new()), "content-type"), ["application/json"]);
}

#[test]
fn form_body_is_urlencoded() {
    let mut d = doc("PURGE", echo_server());
    d.body = RequestBody::Form { fields: vec![KeyValue::new("a b", "c&d"), off("no", "1"), KeyValue::new("e", "\u{1ebf}")] };
    let echo = run(&d, &VarMap::new());
    assert_eq!(echo["method"], "PURGE");
    assert_eq!(headers_named(&echo, "content-type"), ["application/x-www-form-urlencoded"]);
    assert_eq!(echo["body"], "a%20b=c%26d&e=%E1%BA%BF");
}

#[test]
fn variables_substituted_in_url_headers_body_auth() {
    let vars: VarMap = [("base", echo_server()), ("t", "T".into()), ("n", "name".into()), ("m", "POST".into())]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let mut d = doc("{{m}}", "{{base}}/{{n}}".into());
    d.params = vec![KeyValue::new("{{n}}", "{{t}}")];
    d.headers = vec![KeyValue::new("X-{{n}}", "{{ t }}")];
    d.auth = AuthConfig::Bearer { token: "{{t}}".into() };
    d.body = RequestBody::Form { fields: vec![KeyValue::new("{{n}}", "{{t}}")] };
    let echo = run(&d, &vars);
    assert_eq!(echo["method"], "POST");
    assert_eq!(echo["url"], "/name?name=T");
    assert_eq!(headers_named(&echo, "x-name"), ["T"]);
    assert_eq!(headers_named(&echo, "authorization"), ["Bearer T"]);
    assert_eq!(echo["body"], "name=T");
}

#[test]
fn unresolved_listed_and_text_left() {
    let mut d = doc("POST", "http://a.test/x".into());
    d.headers = vec![KeyValue::new("X-A", "{{one}}"), off("X-B", "{{off}}")];
    d.body = RequestBody::Raw { content_type: "text/plain".into(), text: "{{two}} {{one}}".into() };
    let resolved = resolve_request(&d, &VarMap::new()).unwrap();
    assert_eq!(resolved.unresolved, ["one", "two"]);
    assert_eq!(resolved.headers[0], ("X-A".to_string(), "{{one}}".to_string()));
    assert_eq!(resolved.body.as_ref().and_then(|b| b.in_memory()), Some("{{two}} {{one}}".as_bytes()));
}

#[test]
fn url_without_scheme_gets_http() {
    let base = echo_server();
    let bare = base.strip_prefix("http://").unwrap();
    let d = doc("GET", format!("{bare}/x?next=http://b.test"));
    assert!(resolve_request(&d, &VarMap::new()).unwrap().url.starts_with(&format!("{base}/x?next=")));
    assert_eq!(run(&d, &VarMap::new())["method"], "GET");
}

#[test]
fn invalid_url_is_readable_error() {
    for url in ["", "http://", "http://exa mple.test", "ftp://a.test"] {
        let error = resolve_request(&doc("GET", url.into()), &VarMap::new()).unwrap_err().to_string();
        assert!(error.contains("URL"), "{url:?}: {error}");
    }
}

#[test]
fn invalid_header_or_method_is_readable_error() {
    let mut d = doc("GET", "http://a.test".into());
    d.headers = vec![KeyValue::new("bad name", "x")];
    assert!(resolve_request(&d, &VarMap::new()).unwrap_err().to_string().contains("header"));
    d.headers = vec![KeyValue::new("X-A", "a\nb")];
    assert!(resolve_request(&d, &VarMap::new()).unwrap_err().to_string().contains("header"));
    let d = doc("BAD METHOD", "http://a.test".into());
    assert!(resolve_request(&d, &VarMap::new()).unwrap_err().to_string().contains("method"));
}

#[test]
fn connection_refused_is_error_not_panic() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let resolved = resolve_request(&doc("GET", format!("http://127.0.0.1:{port}/?key=secret")), &VarMap::new()).unwrap();
    let error = send_request(&resolved, TIMEOUT).unwrap_err().to_string();
    assert!(error.contains("Couldn't connect"), "{error}");
    assert!(!error.contains("secret"), "{error}");
}

/// Accepts one connection, writes `head`, then stays silent with the connection open.
fn stalling_server(head: &'static str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let _ = stream.write_all(head.as_bytes());
        std::thread::sleep(Duration::from_secs(5));
    });
    url
}

#[test]
fn timeout_is_error() {
    for head in ["", "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nab"] {
        let resolved = resolve_request(&doc("GET", stalling_server(head)), &VarMap::new()).unwrap();
        let error = send_request(&resolved, Duration::from_millis(400)).unwrap_err().to_string();
        assert!(error.contains("Timed out"), "{head:?}: {error}");
    }
}

#[test]
fn oversized_body_is_error() {
    let url = stalling_server("HTTP/1.1 200 OK\r\nContent-Length: 60000000\r\n\r\n");
    let resolved = resolve_request(&doc("GET", url), &VarMap::new()).unwrap();
    assert!(send_request(&resolved, TIMEOUT).unwrap_err().to_string().contains("too large"));
}

#[test]
fn response_reports_status_headers_elapsed() {
    let base = echo_server();
    let resolved = resolve_request(&doc("GET", format!("{base}/redirect")), &VarMap::new()).unwrap();
    let response = send_request(&resolved, TIMEOUT).unwrap();
    assert_eq!((response.status, response.status_text.as_str()), (201, "Created"));
    assert!(response.headers.iter().any(|(k, v)| k == "x-echo" && v == "yes"));
    assert!(response.elapsed_ms < 10_000);
    assert_eq!(response.content_type().as_deref(), Some("application/json"));
    assert!(response.body_text().unwrap().contains("/landed"));
}

#[test]
fn non_utf8_body_text_is_none() {
    let resolved = resolve_request(&doc("GET", format!("{}/bin", echo_server())), &VarMap::new()).unwrap();
    let response = send_request(&resolved, TIMEOUT).unwrap();
    assert_eq!(response.body, [0xff, 0xfe, 0x00]);
    assert_eq!(response.body_text(), None);
    assert_eq!(response.pretty_body(), None);
    assert_eq!(response.content_type(), None);
}

#[test]
fn pretty_body_formats_json_only() {
    let response = |body: &str| ResponseData { status: 200, status_text: "OK".into(), headers: Vec::new(), body: body.into(), ..Default::default() };
    let pretty = response(r#"{"z":1,"a":[true,"x, {\"y\": }"],"e":{},"n":12345678901234567890123}"#).pretty_body().unwrap();
    let expected = "{\n  \"z\": 1,\n  \"a\": [\n    true,\n    \"x, {\\\"y\\\": }\"\n  ],\n  \"e\": {},\n  \"n\": 12345678901234567890123\n}";
    assert_eq!(pretty, expected);
    assert_eq!(response("<a> {b}").pretty_body().as_deref(), Some("<a> {b}"));
}
