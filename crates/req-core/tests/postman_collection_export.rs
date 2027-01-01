//! Postman export: a collection comes back from its export unchanged, and no export holds a secret.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_settings::FolderSettings;
use req_core::postman_collection_export::export_postman_v21;
use req_core::postman_collection_import::import_postman_v21;
use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};

fn shared(fixture: &Fixture, folder: &str, settings: FolderSettings) {
    fixture.ws.write_folder_settings(&path(folder), &settings).unwrap();
}

fn off(row: KeyValue) -> KeyValue {
    KeyValue { enabled: false, description: "why".into(), ..row }
}

fn docs() -> Vec<(&'static str, RequestDoc)> {
    let base = RequestDoc { url: "{{base}}/x".into(), ..RequestDoc::new_inheriting() };
    vec![
        ("shop/users/list", RequestDoc { params: vec![KeyValue::new("q", "50% a+b&c=\u{e9}"), KeyValue::new("n", "{{token}}"), off(KeyValue::new("old", "1"))], headers: vec![KeyValue::new("X-A", "1"), off(KeyValue::new("X-B", "2"))], docs: "Some *notes*".into(), ..base.clone() }),
        ("shop/users/deep/json", RequestDoc { method: "POST".into(), body: RequestBody::Raw { content_type: "application/json".into(), text: "{\"a\": \"\\\"{{token}}\"}".into() }, auth: AuthConfig::None, ..base.clone() }),
        ("shop/path", RequestDoc { url: "{{base}}/:id/x/:t".into(), path_variables: vec![KeyValue { description: "why".into(), ..KeyValue::new("id", "a b/50%+c") }, KeyValue::new("t", "{{token}}")], ..base.clone() }),
        ("shop/form", RequestDoc { method: "PUT".into(), body: RequestBody::Form { fields: vec![KeyValue::new("a", "b c"), off(KeyValue::new("d", "e"))] }, auth: AuthConfig::Basic { username: "me".into(), password: "{{token}}".into() }, ..base.clone() }),
        ("shop/key", RequestDoc { url: "https://api.example.com:8080/v1/items".into(), auth: AuthConfig::ApiKey { key: "X-Api-Key".into(), value: "{{token}}".into(), in_query: true }, ..base.clone() }),
        ("shop/graph", RequestDoc { method: "POST".into(), body: RequestBody::Graphql { query: "query Q { a }".into(), variables: "{\"t\": \"{{token}}\"}".into(), operation_name: "Q".into() }, ..base.clone() }),
        ("shop/parts", RequestDoc { method: "POST".into(), body: RequestBody::Multipart { parts: vec![MultipartPart { content_type: "text/csv".into(), ..MultipartPart::text("t", "1,2") }] }, ..base }),
    ]
}

#[test]
fn a_collection_survives_export_and_import() {
    let fixture = Fixture::new();
    fixture.shop_dev("http://a.test", 80);
    for (item, doc) in docs() {
        fixture.ws.write_request(&path(item), &doc).unwrap();
    }
    shared(&fixture, "shop", FolderSettings { auth: AuthConfig::Bearer { token: "{{token}}".into() }, variables: vec![KeyValue::new("region", "eu")], docs: "All of *it*".into(), ..Default::default() });
    shared(&fixture, "shop/users", FolderSettings { auth: AuthConfig::Basic { username: "u".into(), password: "{{token}}".into() }, docs: "# Users".into(), ..Default::default() });

    let export = export_postman_v21(&fixture.ws, "shop", Some("dev")).unwrap();
    assert_eq!((export.requests, export.notes.as_slice()), (7, &[][..]));
    let text = export.json.to_string();
    assert!(!text.contains(TOKEN) && text.contains("\"http://a.test\""), "{text}");
    let token = export.json["variable"].as_array().unwrap().iter().find(|v| v["key"] == "token").unwrap();
    assert_eq!((token["value"].as_str(), token["type"].as_str()), (Some(""), Some("secret")));

    let back = import_postman_v21(&export.json, &fixture.ws).unwrap();
    assert_eq!((back.collection.as_str(), back.requests, back.skipped), ("shop (2)", 7, vec![]));
    for (item, doc) in docs() {
        assert_eq!(fixture.ws.read_request(&path(&item.replacen("shop", "shop (2)", 1))).unwrap(), doc, "{item}");
    }
    for folder in ["shop", "shop/users"] {
        let settings = |name: &str| fixture.ws.read_folder_settings(&path(name)).unwrap();
        let (back, was) = (settings(&folder.replacen("shop", "shop (2)", 1)), settings(folder));
        assert_eq!((back.auth, back.docs), (was.auth, was.docs));
    }
    let env = fixture.environments("shop (2)").load("shop (2)").unwrap();
    assert_eq!(env.variables, [EnvVar::new("token", "")]);
}

#[test]
fn no_secret_leaves_with_an_export() {
    let fixture = Fixture::new();
    fixture.shop_dev("http://a.test", 80);
    let store = fixture.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar { secret: false, ..EnvVar::new("link", format!("http://a.test/?t={TOKEN}")) });
    store.save(&dev).unwrap();
    // Another environment's secret counts too.
    store.save(&Environment { name: "prod".into(), variables: vec![EnvVar::new("token", "prod-secret-value")], ..Default::default() }).unwrap();
    let doc = RequestDoc {
        method: "POST".into(),
        url: format!("http://a.test/{TOKEN}"),
        params: vec![KeyValue::new("x", "prod-secret-value")],
        headers: vec![KeyValue::new("Authorization", "Bearer typed-by-hand")],
        auth: AuthConfig::Basic { username: "u".into(), password: "typed-password".into() },
        body: RequestBody::Raw { content_type: "application/json".into(), text: format!("{{\"password\": \"typed-json-pass\", \"t\": \"{TOKEN}\"}}") },
        docs: format!("use {TOKEN}"),
        ..Default::default()
    };
    fixture.ws.write_request(&path("shop/leaky"), &doc).unwrap();
    let export = export_postman_v21(&fixture.ws, "shop", Some("dev")).unwrap();
    let text = export.json.to_string();
    for value in [TOKEN, "prod-secret-value", "typed-by-hand", "typed-password", "typed-json-pass"] {
        assert!(!text.contains(value), "{value}: {text}");
        assert!(!export.notes.join("\n").contains(value));
    }
    assert!(export.notes[0].contains("auth_password"), "{:?}", export.notes);
    assert!(export_postman_v21(&fixture.ws, "nope", None).is_err());
}

#[test]
fn what_folders_share_is_written_into_requests_where_postman_has_no_place_for_it() {
    let fixture = Fixture::new();
    shared(&fixture, "shop", FolderSettings { base_url: "https://api.test/v1/".into(), headers: vec![KeyValue::new("X-Team", "web")], ..Default::default() });
    let mut doc = RequestDoc { url: "/items".into(), ..RequestDoc::new_inheriting() };
    doc.settings.verify_tls = false;
    doc.body = RequestBody::Binary { path: "C:\\Users\\me\\private\\a.bin".into(), content_type: String::new() };
    fixture.ws.write_request(&path("shop/items"), &doc).unwrap();
    let export = export_postman_v21(&fixture.ws, "shop", None).unwrap();
    let request = &export.json["item"][0]["request"];
    assert_eq!((request["url"]["raw"].as_str(), request["header"][0]["key"].as_str()), (Some("https://api.test/v1/items"), Some("X-Team")));
    assert_eq!(request["url"]["host"], serde_json::json!(["api", "test"]));
    assert!(request["auth"].is_null(), "still inherited");
    assert_eq!(request["body"]["file"]["src"], "a.bin", "the folders of this machine stay here");
    assert_eq!(export.notes.len(), 2, "{:?}", export.notes);
}
