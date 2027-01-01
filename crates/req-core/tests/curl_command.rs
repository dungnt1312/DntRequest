//! cURL import / export.

use req_core::curl_command::{parse_curl, to_curl};
use req_core::http_request_sender::resolve_request;
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::variable_substitution::VarMap;

fn raw(content_type: &str, text: &str) -> RequestBody {
    RequestBody::Raw { content_type: content_type.into(), text: text.into() }
}

#[test]
fn parse_curl_basic() {
    let doc = parse_curl(r#"curl -X POST 'https://a.test/x?y=1' -H 'A: b' -d '{"k":1}'"#).unwrap();
    assert_eq!(doc.method, "POST");
    assert_eq!(doc.url, "https://a.test/x");
    assert_eq!(doc.params, [KeyValue::new("y", "1")]);
    assert_eq!(doc.headers, [KeyValue::new("A", "b")]);
    assert_eq!(doc.body, raw("application/x-www-form-urlencoded", r#"{"k":1}"#));
    let doc = parse_curl(r#"curl.exe https://a.test -H "content-type: application/json" --data-raw "{\"k\":1}""#).unwrap();
    assert_eq!(doc.body, raw("application/json", r#"{"k":1}"#));
}

#[test]
fn parse_curl_multiline_backslash_and_caret() {
    for text in ["curl \\\n  --request PUT \\\r\n  --url https://a.test/x \\\n  --header 'A: b'", "CURL ^\r\n -X PUT ^\n https://a.test/x ^\r\n -H \"A: b\""] {
        let doc = parse_curl(text).unwrap();
        assert_eq!((doc.method.as_str(), doc.url.as_str()), ("PUT", "https://a.test/x"), "{text:?}");
        assert_eq!(doc.headers, [KeyValue::new("A", "b")]);
    }
}

#[test]
fn parse_curl_user_is_basic_auth() {
    for flag in ["-u 'me:p:w'", "--user me:p:w", "-sume:p:w"] {
        let doc = parse_curl(&format!("curl {flag} https://a.test")).unwrap();
        assert_eq!(doc.auth, AuthConfig::Basic { username: "me".into(), password: "p:w".into() }, "{flag}");
    }
    let doc = parse_curl("curl https://a.test -H 'Authorization: Bearer abc'").unwrap();
    assert_eq!(doc.auth, AuthConfig::Bearer { token: "abc".into() });
    assert!(doc.headers.is_empty());
}

#[test]
fn parse_curl_data_without_method_is_post() {
    let doc = parse_curl("curl -sLk --compressed -i -v -o out.txt --max-time 5 https://a.test -d a=1 --data b=2").unwrap();
    assert_eq!((doc.method.as_str(), doc.url.as_str()), ("POST", "https://a.test"));
    assert_eq!(doc.body, raw("application/x-www-form-urlencoded", "a=1&b=2"));
    let doc = parse_curl("curl -G https://a.test/s?x=1 -d 'q=a%20b' --data-urlencode 'n=c d&e'").unwrap();
    assert_eq!(doc.method, "GET");
    assert_eq!(doc.body, RequestBody::None);
    assert_eq!(doc.params, [KeyValue::new("x", "1"), KeyValue::new("q", "a b"), KeyValue::new("n", "c d&e")]);
}

#[test]
fn parse_curl_other_flags() {
    let doc = parse_curl(r#"curl https://a.test --json '{"a":1}' -b 'sid=1' -A agent/1 -e https://r.test"#).unwrap();
    assert_eq!(doc.method, "POST");
    assert_eq!(doc.body, raw("application/json", r#"{"a":1}"#));
    for (key, value) in [("Content-Type", "application/json"), ("Accept", "application/json"), ("Cookie", "sid=1"), ("User-Agent", "agent/1"), ("Referer", "https://r.test")] {
        assert!(doc.headers.contains(&KeyValue::new(key, value)), "{key}");
    }
    assert_eq!(parse_curl("curl -I https://a.test").unwrap().method, "HEAD");
    assert_eq!(parse_curl("https://a.test/x").unwrap().url, "https://a.test/x");
    assert_eq!(parse_curl("curl $'https://a.test' --data-raw $'a\\nb\\'c'").unwrap().body, raw("application/x-www-form-urlencoded", "a\nb'c"));
}

#[test]
fn parse_curl_garbage_is_error() {
    for text in ["", "   ", "curl", "hello world", "just some text.", "curl -X POST", "curl 'https://a.test", "curl https://a.test -H", "curl https://a.test -F f=@x", "curl https://a.test -d @file.json"] {
        assert!(parse_curl(text).is_err(), "{text:?}");
    }
}

#[test]
fn to_curl_roundtrips_through_parse() {
    let doc = RequestDoc {
        method: "PATCH".into(),
        url: "https://a.test/x".into(),
        params: vec![KeyValue::new("q", "a b&c")],
        headers: vec![KeyValue::new("X-Quote", "it's"), KeyValue::new("X-Empty", "")],
        body: raw("application/json", "{\n\t\"a\": \"it's \\\\ \u{1ebf}\"\n}"),
        auth: AuthConfig::Bearer { token: "t".into() },
        ..Default::default()
    };
    let command = to_curl(&resolve_request(&doc, &VarMap::new()).unwrap()).unwrap();
    assert!(!command.contains('\n'), "{command}");
    assert!(command.starts_with("curl -X PATCH 'https://a.test/x?q=a%20b%26c'"), "{command}");
    assert!(command.contains(r"'X-Quote: it'\''s'"), "{command}");
    let back = parse_curl(&command).unwrap();
    assert_eq!((back.method, back.url, back.params), (doc.method, doc.url, doc.params));
    assert_eq!(back.body, doc.body);
    assert_eq!(back.auth, doc.auth);
    assert!(doc.headers.iter().all(|h| back.headers.contains(h)), "{:?}", back.headers);
}

#[test]
fn to_curl_method_flag() {
    let command = |method: &str, body: RequestBody| {
        let doc = RequestDoc { method: method.into(), url: "http://a.test/".into(), body, ..Default::default() };
        to_curl(&resolve_request(&doc, &VarMap::new()).unwrap()).unwrap()
    };
    assert_eq!(command("GET", RequestBody::None), "curl 'http://a.test/'");
    assert_eq!(command("HEAD", RequestBody::None), "curl -I 'http://a.test/'");
    assert!(command("GET", raw("text/plain", "@x")).starts_with("curl -X GET "));
    assert!(command("GET", raw("text/plain", "@x")).ends_with("--data-raw '@x'"));
}
