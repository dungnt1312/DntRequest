//! A cURL command pasted into the URL field: what counts as one, and what the open request becomes.

use req_core::curl_paste::{CurlFill, fill_from_curl, is_curl_command};
use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use req_core::request_settings::{ProxySetting, RequestSettings};

fn fill(command: &str) -> CurlFill {
    fill_from_curl(&RequestDoc::new_inheriting(), command).expect("a cURL command").unwrap_or_else(|e| panic!("{command}: {e:#}"))
}

fn problem(command: &str) -> String {
    format!("{:#}", fill_from_curl(&RequestDoc::default(), command).expect("a cURL command").err().unwrap_or_else(|| panic!("{command} was accepted")))
}

fn json(text: &str) -> RequestBody {
    RequestBody::Raw { content_type: "application/json".into(), text: text.into() }
}

fn target(doc: &RequestDoc) -> (&str, &str) {
    (&doc.method, &doc.url)
}

#[test]
fn recognizes_a_curl_command() {
    for text in ["curl https://a.test", "  CURL.EXE https://a.test", "$ curl https://a.test", "curl \\\n https://a.test", "curl\thttps://a.test", "\n$  curl -I a.test\n", "curl ^\r\n https://a.test"] {
        assert!(is_curl_command(text), "{text:?}");
    }
}

#[test]
fn leaves_other_text_alone() {
    for text in ["", "c", "curl", "curl ", "$ curl", "$", "curly https://a.test", "curl.example.com/x", "https://a.test/curl x", "https://curl.se", "echo curl https://a.test", "{{base_url}}/curl", "\u{1ec7}\u{1ec7}\u{1ec7}\u{1ec7}\u{1ec7}\u{1ec7}\u{1ec7}\u{1ec7}\u{1ec7}"] {
        assert!(!is_curl_command(text), "{text:?}");
        assert!(fill_from_curl(&RequestDoc::default(), text).is_none(), "{text:?}");
    }
}

#[test]
fn get_with_query_and_headers() {
    let doc = fill("curl 'https://httpbin.org/get?page=1&limit=25' -H 'Accept: application/json' -H 'X-Request-Id: demo-001'").request;
    assert_eq!(target(&doc), ("GET", "https://httpbin.org/get"));
    assert_eq!(doc.params, [KeyValue::new("page", "1"), KeyValue::new("limit", "25")]);
    assert_eq!(doc.headers, [KeyValue::new("Accept", "application/json"), KeyValue::new("X-Request-Id", "demo-001")]);
    assert_eq!((doc.body, doc.auth), (RequestBody::None, AuthConfig::None));
}

#[test]
fn post_with_json() {
    let doc = fill(r#"curl -X POST 'https://jsonplaceholder.typicode.com/posts' -H 'Content-Type: application/json' -d '{"title":"hello","body":"from req studio","userId":1}'"#).request;
    assert_eq!(target(&doc), ("POST", "https://jsonplaceholder.typicode.com/posts"));
    assert_eq!(doc.headers, [KeyValue::new("Content-Type", "application/json")]);
    assert_eq!(doc.body, json(r#"{"title":"hello","body":"from req studio","userId":1}"#));
}

#[test]
fn urlencoded_fields_become_a_readable_form() {
    let doc = fill("curl -X POST 'https://httpbin.org/post' -H 'Content-Type: application/x-www-form-urlencoded' --data-urlencode 'username=ada' --data-urlencode 'note=xin ch\u{e0}o'").request;
    assert_eq!(target(&doc), ("POST", "https://httpbin.org/post"));
    assert_eq!(doc.body, RequestBody::Form { fields: vec![KeyValue::new("username", "ada"), KeyValue::new("note", "xin ch\u{e0}o")] });
}

#[test]
fn urlencoded_data_that_is_no_plain_form_stays_as_written() {
    let raw = |content_type: &str, text: &str| RequestBody::Raw { content_type: content_type.into(), text: text.into() };
    let form = "application/x-www-form-urlencoded";
    assert_eq!(fill("curl a.test/x --data-urlencode 'a=1 2' -d b=3").request.body, raw(form, "a=1%202&b=3"));
    assert_eq!(fill("curl a.test/x --data-urlencode 'only text'").request.body, raw(form, "only%20text"));
    assert_eq!(fill("curl a.test/x -H 'Content-Type: text/plain' --data-urlencode 'a=1 2'").request.body, raw("text/plain", "a=1%202"));
}

#[test]
fn multipart_text_fields() {
    let doc = fill("curl -X POST 'https://httpbin.org/post' -F 'name=ada' -F 'role=admin'").request;
    assert_eq!(target(&doc), ("POST", "https://httpbin.org/post"));
    assert_eq!(doc.body, RequestBody::Multipart { parts: vec![MultipartPart::text("name", "ada"), MultipartPart::text("role", "admin")] });
    let doc = fill("curl https://a.test -F 'meta={\"a\":1};type=application/json' --form-string 'raw=@x;type=y'").request;
    assert_eq!(doc.method, "POST");
    let typed = MultipartPart { content_type: "application/json".into(), ..MultipartPart::text("meta", r#"{"a":1}"#) };
    assert_eq!(doc.body, RequestBody::Multipart { parts: vec![typed, MultipartPart::text("raw", "@x;type=y")] });
}

#[test]
fn user_becomes_basic_auth() {
    let doc = fill("curl -u 'ada:s3cret' 'https://httpbin.org/basic-auth/ada/s3cret'").request;
    assert_eq!(target(&doc), ("GET", "https://httpbin.org/basic-auth/ada/s3cret"));
    assert_eq!(doc.auth, AuthConfig::Basic { username: "ada".into(), password: "s3cret".into() });
}

#[test]
fn follow_redirects_and_insecure() {
    let current = RequestDoc { settings: RequestSettings { follow_redirects: false, ..Default::default() }, ..Default::default() };
    let doc = fill_from_curl(&current, "curl -L 'https://httpbin.org/cookies/set?session=abc123'").unwrap().unwrap().request;
    assert_eq!(target(&doc), ("GET", "https://httpbin.org/cookies/set"));
    assert_eq!(doc.params, [KeyValue::new("session", "abc123")]);
    assert!(doc.settings.follow_redirects && doc.settings.verify_tls);
    for flag in ["-k", "--insecure", "-skL"] {
        assert!(!fill(&format!("curl {flag} https://a.test")).request.settings.verify_tls, "{flag}");
    }
}

#[test]
fn bearer_header_becomes_bearer_auth() {
    let doc = fill("curl 'https://httpbin.org/bearer' -H 'Authorization: Bearer demo-token-123'").request;
    assert_eq!(target(&doc), ("GET", "https://httpbin.org/bearer"));
    assert_eq!(doc.auth, AuthConfig::Bearer { token: "demo-token-123".into() });
    assert!(doc.headers.is_empty());
}

#[test]
fn windows_double_quotes() {
    let doc = fill(r#"curl.exe -X POST "https://httpbin.org/post" -H "Content-Type: application/json" -d "{\"a\":1}""#).request;
    assert_eq!(target(&doc), ("POST", "https://httpbin.org/post"));
    assert_eq!(doc.body, json(r#"{"a":1}"#));
}

#[test]
fn multi_line_commands_of_every_shell() {
    for (mark, line_end) in [("\\", "\n"), ("\\", "\r\n"), ("`", "\r\n"), ("^", "\r\n")] {
        let text = format!("$ curl \"https://a.test/x?y=1\" {mark}{line_end}  -H \"Content-Type: application/json\" {mark}{line_end}  -b \"sid=1\" {mark}{line_end}  -d \"{{}}\"{line_end}");
        let doc = fill(&text).request;
        assert_eq!(target(&doc), ("POST", "https://a.test/x"), "{text:?}");
        assert_eq!(doc.params, [KeyValue::new("y", "1")]);
        assert_eq!(doc.headers, [KeyValue::new("Content-Type", "application/json"), KeyValue::new("Cookie", "sid=1")], "{text:?}");
        assert_eq!(doc.body, json("{}"));
    }
}

/// The browsers' "Copy as cURL (cmd)" puts `^` before every special character.
#[test]
fn browser_copy_for_cmd() {
    let doc = fill("curl ^\"https://a.test/x?a=1^&b=2^\" ^\r\n  -H ^\"content-type: application/json^\" ^\r\n  --data-raw ^\"^{^\\^\"k^\\^\":^\\^\"a^^b^\\^\"^}^\"").request;
    assert_eq!(target(&doc), ("POST", "https://a.test/x"));
    assert_eq!(doc.params, [KeyValue::new("a", "1"), KeyValue::new("b", "2")]);
    assert_eq!(doc.body, json(r#"{"k":"a^b"}"#));
    // Without cmd's `^"` a caret is a plain character.
    assert_eq!(fill(r#"curl a.test/x -H 'content-type: application/json' -d "a^""#).request.body, json("a^"));
}

#[test]
fn keeps_what_a_command_cannot_say() {
    let current = RequestDoc {
        method: "DELETE".into(),
        url: "https://old.test".into(),
        params: vec![KeyValue::new("old", "1")],
        headers: vec![KeyValue::new("Old", "1")],
        body: json("{}"),
        auth: AuthConfig::Bearer { token: "old".into() },
        docs: "notes".into(),
        settings: RequestSettings { timeout_seconds: Some(5), verify_tls: false, follow_redirects: false, proxy: ProxySetting::None, ..Default::default() },
        ..Default::default()
    };
    let doc = fill_from_curl(&current, "curl https://new.test").unwrap().unwrap().request;
    // Certificate checks do not stay off for a new address.
    let settings = RequestSettings { verify_tls: true, ..current.settings.clone() };
    assert_eq!(doc, RequestDoc { url: "https://new.test".into(), docs: "notes".into(), settings, ..Default::default() });
}

#[test]
fn names_what_was_ignored() {
    let done = fill("curl -sS --compressed -o out.txt --proxy http://p.test:1 -K conf --config conf -x http://q.test https://a.test --retry 3 --frob -b jar.txt -H @headers.txt -o two.txt");
    assert_eq!(done.request, RequestDoc { url: "https://a.test".into(), ..Default::default() });
    assert_eq!(done.ignored, ["-o", "--proxy", "-K", "--config", "-x", "--retry", "--frob", "-b", "-H @file"]);
    assert_eq!(fill("curl https://a.test -o x --proxy y").message(), "Filled from cURL. Ignored: -o, --proxy");
    assert_eq!(fill("curl -s https://a.test").message(), "Filled from cURL");
}

#[test]
fn stops_at_a_second_request_or_command() {
    for (rest, named) in [("--next https://b.test -H 'B: 2'", "everything after --next"), ("| grep -H 'B: 2'", "everything after |"), ("\ncurl https://b.test -H 'B: 2'", "everything after curl")] {
        let done = fill(&format!("curl https://a.test -H 'A: 1' {rest}"));
        assert_eq!((done.request.url.as_str(), done.request.headers), ("https://a.test", vec![KeyValue::new("A", "1")]), "{rest}");
        assert_eq!(done.ignored, [named]);
    }
}

#[test]
fn files_are_refused_and_never_read() {
    for part in ["-F 'f=@secret.txt'", "-F 'f=<secret.txt'", "--data-binary @secret.txt", "-d @secret.txt", "--json @secret.txt", "--data-urlencode f@secret.txt", "-T secret.txt"] {
        let text = problem(&format!("curl https://a.test {part}"));
        assert!(text.contains("file") && text.contains("secret.txt"), "{part}: {text}");
    }
}

#[test]
fn says_what_was_not_understood() {
    assert!(problem("curl 'https://a.test").contains("closing quote"));
    assert!(problem("curl https://a.test -H").contains("-H is missing its value"));
    for text in ["curl --version", "curl is a tool", "curl ''"] {
        assert!(problem(text).contains("no URL"), "{text}");
    }
    assert!(problem("curl https://a.test -d a=1 -F b=2").contains("-F"));
}

/// `-k` in a copied command would otherwise go unseen until somebody listens.
#[test]
fn says_that_the_certificate_is_not_checked_any_more() {
    for flag in ["-k", "--insecure", "-sk"] {
        let done = fill(&format!("curl {flag} https://a.test -o x"));
        assert!(!done.request.settings.verify_tls && done.turns_tls_off(), "{flag}");
        assert_eq!(done.message(), "Filled from cURL. Certificate checks turned off by -k: anybody on the way could read this request. Ignored: -o");
    }
    assert!(!fill("curl https://a.test").turns_tls_off());
}
