//! Host patterns and the check for secrets on their way out.

use req_core::egress_guard::{check, host_allowed};
use req_core::environment_store::{EnvVar, Environment};
use req_core::http_request_sender::resolve_request;
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::secret_mask::SecretSet;
use req_core::variable_substitution::VarMap;

fn list(patterns: &[&str]) -> Vec<String> {
    patterns.iter().map(|p| p.to_string()).collect()
}

#[test]
fn exact_wildcard_port_and_ipv6() {
    let allowed = |host: &str, port, pattern: &str| host_allowed("https", host, Some(port), &list(&[pattern]));
    assert!(allowed("api.example.com", 443, "API.Example.com"));
    assert!(allowed("api.example.com.", 443, "api.example.com"));
    assert!(allowed("a.b.example.com", 443, "*.example.com"));
    for host in ["example.com", "evilexample.com", "example.com.evil.test"] {
        assert!(!allowed(host, 443, "*.example.com"), "{host}");
    }
    assert!(allowed("localhost", 8080, "localhost:8080"));
    assert!(!allowed("localhost", 8081, "localhost:8080"));
    assert!(allowed("[::1]", 443, "::1") && allowed("::1", 80, "[0:0::1]:80") && !allowed("[::1]", 81, "[::1]"));
    assert!(!allowed("[::1]", 81, "[::1]:80") && !allowed("[::2]", 80, "::1"));
    for bad in ["*", "", "a.test/x", "a.test:x", "u@a.test"] {
        assert!(!allowed("a.test", 80, bad), "{bad}");
    }
}

/// L3 of the first review: an entry used to cover every port, and the same host without TLS.
#[test]
fn an_entry_stands_for_the_default_port_and_for_tls() {
    let allowed = |url: &str, pattern: &str| {
        let url = reqwest::Url::parse(url).unwrap();
        host_allowed(url.scheme(), url.host_str().unwrap(), url.port(), &list(&[pattern]))
    };
    for (url, pattern, expected) in [
        ("https://a.test/", "a.test", true),
        ("https://a.test:8443/", "a.test", false),
        ("https://a.test:8443/", "a.test:8443", true),
        ("http://a.test/", "a.test", false),
        ("http://a.test/", "http://a.test", true),
        ("http://a.test:81/", "http://a.test", false),
        ("https://a.test/", "http://a.test", true),
        ("ws://a.test/", "a.test", false),
        ("wss://a.test/", "a.test", true),
        ("http://127.0.0.1:9/", "127.0.0.1:9", true),
        ("http://localhost/", "localhost", true),
        ("http://localhost.a.test/", "localhost.a.test", false),
    ] {
        assert_eq!(allowed(url, pattern), expected, "{url} with {pattern}");
    }
}

fn secrets() -> SecretSet {
    SecretSet::of(&Environment { variables: vec![EnvVar::new("token", "tok en/123")], ..Default::default() })
}

fn verdict(doc: &RequestDoc, allowed: &[&str]) -> Result<(), String> {
    let vars: VarMap = [("token".to_string(), "tok en/123".to_string())].into();
    check(&resolve_request(doc, &vars).unwrap(), &secrets(), &list(allowed)).map_err(|e| e.to_string())
}

#[test]
fn secret_in_url_header_or_body_needs_an_allowed_host() {
    let base = RequestDoc { url: "http://other.test/x".into(), ..Default::default() };
    let docs = [
        RequestDoc { url: "http://other.test/{{token}}".into(), ..base.clone() },
        RequestDoc { params: vec![KeyValue::new("k", "{{token}}")], ..base.clone() },
        RequestDoc { headers: vec![KeyValue::new("X-Key", "{{token}}")], ..base.clone() },
        RequestDoc { auth: AuthConfig::Basic { username: "u".into(), password: "{{token}}".into() }, ..base.clone() },
        RequestDoc { body: RequestBody::Raw { content_type: String::new(), text: "{{token}}".into() }, ..base.clone() },
    ];
    for doc in &docs {
        let error = verdict(doc, &["api.test", "*.api.test"]).unwrap_err();
        assert_eq!(error, "Blocked: secret \"token\" may only be sent to api.test, *.api.test", "{doc:?}");
        assert!(verdict(doc, &[]).unwrap_err().ends_with("no host is allowed yet"));
        assert_eq!(verdict(doc, &["http://other.test"]), Ok(()));
    }
    assert_eq!(verdict(&base, &[]), Ok(()), "no secret, any host");
}

#[test]
fn host_header_and_userinfo_do_not_get_around() {
    let mut doc = RequestDoc { url: "http://api.test@other.test/{{token}}".into(), ..Default::default() };
    assert!(verdict(&doc, &["http://api.test"]).is_err());
    doc.url = "http://api.test/{{token}}".into();
    assert_eq!(verdict(&doc, &["http://api.test"]), Ok(()));
    doc.headers = vec![KeyValue::new("Host", "other.test")];
    assert!(verdict(&doc, &["http://api.test"]).is_err());
}

#[test]
fn host_patterns_are_validated_and_derived_from_urls() {
    use req_core::egress_guard::{is_host_pattern, pattern_for_url};
    for good in ["api.example.com", "*.example.com", "127.0.0.1:8080", "[::1]:80", "localhost", "http://a.test", "http://*.a.test:81"] {
        assert!(is_host_pattern(good), "{good}");
    }
    for bad in ["", "https://a.test", "http://", "a.test/x", "a b", "*", "*.", "a.*.test", "a.test:0", "a.test:x", "{{host}}", "u@a.test"] {
        assert!(!is_host_pattern(bad), "{bad}");
    }
    assert_eq!(pattern_for_url("http://127.0.0.1:8080/x?a=1").as_deref(), Some("127.0.0.1:8080"));
    assert_eq!(pattern_for_url("https://API.Example.com/x").as_deref(), Some("api.example.com"));
    assert_eq!(pattern_for_url("http://api.example.com:81/x").as_deref(), Some("http://api.example.com:81"));
    assert_eq!(pattern_for_url("{{base}}/x"), None);
    assert_eq!(pattern_for_url("http://{{host}}/x"), None);
}
