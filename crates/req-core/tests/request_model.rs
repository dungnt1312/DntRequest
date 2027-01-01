//! The request file format: every field optional, old files load unchanged, new fields round-trip.

use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, PartKind, RequestBody, RequestDoc};
use req_core::request_settings::{HttpVersion, ProxySetting, RequestSettings};

#[test]
fn request_doc_roundtrip_json() {
    let doc = RequestDoc {
        method: "POST".into(),
        url: "{{base}}/users".into(),
        params: vec![KeyValue::new("page", "1")],
        headers: vec![KeyValue { enabled: false, description: "why".into(), ..KeyValue::new("X-A", "b") }],
        body: RequestBody::Raw { content_type: "application/json".into(), text: "{\"a\":1}".into() },
        auth: AuthConfig::ApiKey { key: "k".into(), value: "v".into(), in_query: true },
        docs: "create user".into(),
        ..Default::default()
    };
    let text = serde_json::to_string_pretty(&doc).unwrap();
    assert_eq!(serde_json::from_str::<RequestDoc>(&text).unwrap(), doc);
}

#[test]
fn missing_and_unknown_fields_still_load() {
    let doc: RequestDoc = serde_json::from_str(r#"{"url":"http://a.test","future":1,"headers":[{"key":"A","value":"b"}],"body":{"type":"raw","text":"x"}}"#).unwrap();
    assert_eq!(doc.method, "GET");
    assert!(doc.headers[0].enabled);
    assert_eq!(doc.body, RequestBody::Raw { content_type: String::new(), text: "x".into() });
    assert_eq!(doc.auth, AuthConfig::None);
    let old: RequestDoc = serde_json::from_str(r#"{"description":"notes"}"#).unwrap();
    assert_eq!(old.docs, "notes");
    assert_eq!(serde_json::to_value(&old).unwrap()["docs"], "notes");
}

/// A file exactly as v0.2 wrote it.
const OLD_FILE: &str = r#"{
  "method": "POST",
  "url": "{{base}}/users",
  "params": [],
  "headers": [
    {
      "key": "X-A",
      "value": "b",
      "enabled": true
    }
  ],
  "body": {
    "type": "form",
    "fields": []
  },
  "auth": {
    "type": "none"
  },
  "docs": ""
}"#;

#[test]
fn old_files_load_and_save_unchanged() {
    let doc: RequestDoc = serde_json::from_str(OLD_FILE).unwrap();
    assert_eq!((&doc.auth, &doc.settings), (&AuthConfig::None, &RequestSettings::default()));
    assert_eq!(serde_json::to_string_pretty(&doc).unwrap(), OLD_FILE);
    let bare: RequestDoc = serde_json::from_str("{}").unwrap();
    assert_eq!(bare.auth, AuthConfig::None, "only new requests inherit");
    assert_eq!(RequestDoc::new_inheriting().auth, AuthConfig::Inherit);
}

#[test]
fn new_fields_roundtrip_and_partial_ones_get_defaults() {
    let mut doc = RequestDoc::new_inheriting();
    doc.settings = RequestSettings { timeout_seconds: Some(5), verify_tls: false, proxy: ProxySetting::Url { url: "http://p.test:1".into() }, http_version: HttpVersion::Http2, ..Default::default() };
    for body in [
        RequestBody::Multipart { parts: vec![MultipartPart::text("a", "1"), MultipartPart { content_type: "image/png".into(), ..MultipartPart::file("f", "shop/a.png") }] },
        RequestBody::Binary { path: "shop/a.bin".into(), content_type: String::new() },
    ] {
        doc.body = body;
        let text = serde_json::to_string(&doc).unwrap();
        assert_eq!(serde_json::from_str::<RequestDoc>(&text).unwrap(), doc);
    }
    let partial: RequestDoc = serde_json::from_str(r#"{"settings":{"follow_redirects":false,"http_version":"1.1"},"body":{"type":"multipart","parts":[{"key":"k","value":"v"},{"key":"f","type":"file","value":"x"}]}}"#).unwrap();
    assert_eq!(partial.settings, RequestSettings { follow_redirects: false, http_version: HttpVersion::Http11, ..Default::default() });
    let RequestBody::Multipart { parts } = &partial.body else { panic!("{partial:?}") };
    assert!(parts[0].enabled && parts[0].kind == PartKind::Text && parts[1].kind == PartKind::File);
    assert_eq!(partial.body.file_paths(), ["x"]);
}
