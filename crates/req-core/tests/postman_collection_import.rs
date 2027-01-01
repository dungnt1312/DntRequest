//! Postman v2.1 collection import into a real temp workspace.

use req_core::collection_environment_store::CollectionEnvironments;
use req_core::item_path::ItemPath;
use req_core::postman_collection_import::import_postman_v21;
use req_core::collection_settings::CollectionSettings;
use req_core::folder_settings::Inherited;
use req_core::postman_environment_import::{import_postman_environment, is_postman_environment};
use req_core::request_model::{MultipartPart, AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::workspace_store::{TreeNode, Workspace};
use serde_json::{Value, json};
use std::path::PathBuf;

const SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

struct TempWorkspace(PathBuf, Workspace);

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_workspace(tag: &str) -> TempWorkspace {
    let dir = std::env::temp_dir().join(format!("req-postman-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ws = Workspace::open(dir.join("workspace")).unwrap().with_data_dir(dir.join("data"));
    TempWorkspace(dir, ws)
}

fn read(ws: &TempWorkspace, path: &str) -> RequestDoc {
    ws.1.read_request(&ItemPath::parse(path).unwrap()).unwrap()
}

fn collection(name: &str, items: Value) -> Value {
    json!({"info": {"name": name, "schema": SCHEMA}, "item": items})
}

#[test]
fn import_postman_nested_folders_auth_and_variables() {
    let ws = temp_workspace("nested");
    let mut json = collection("Shop: API", json!([
        {"name": "users", "auth": {"type": "basic", "basic": [{"key": "username", "value": "u"}, {"key": "password", "value": "p"}]}, "item": [
            {"name": "admin", "item": [{"name": "create", "request": {
                "method": "POST",
                "url": {"raw": "{{base}}/users?a=x%20y", "query": [{"key": "a", "value": "x%20y"}, {"key": "b", "value": "2", "disabled": true}]},
                "header": [{"key": "X-A", "value": "1"}, {"key": "X-B", "value": "2", "disabled": true}],
                "body": {"mode": "raw", "raw": "{\"n\":1}", "options": {"raw": {"language": "json"}}}
            }}]},
            {"name": "login", "request": {"method": "POST", "url": "{{base}}/login?z=1", "auth": {"type": "noauth"},
                "body": {"mode": "urlencoded", "urlencoded": [{"key": "user", "value": "a b"}, {"key": "old", "value": "1", "disabled": true}]}}}
        ]},
        {"name": "me", "request": {"url": "{{base}}/me", "auth": {"type": "inherit"}}},
        {"name": "keyed", "request": {"url": "{{base}}/k", "auth": {"type": "apikey", "apikey": [{"key": "key", "value": "X-K"}, {"key": "value", "value": "v"}, {"key": "in", "value": "query"}]}}}
    ]));
    json["auth"] = json!({"type": "bearer", "bearer": [{"key": "token", "value": "{{tok}}"}]});
    json["variable"] = json!([{"key": "base", "value": "http://a.test"}, {"key": "tok", "value": "s", "type": "secret"}, {"key": "n", "value": 5, "disabled": true}]);

    let summary = import_postman_v21(&json, &ws.1).unwrap();
    assert_eq!((summary.collection.as_str(), summary.requests), ("Shop- API", 4));
    assert!(summary.skipped.is_empty(), "{:?}", summary.skipped);

    let create = read(&ws, "Shop- API/users/admin/create");
    assert_eq!((create.method.as_str(), create.url.as_str()), ("POST", "{{base}}/users"));
    assert_eq!(create.params, [KeyValue::new("a", "x y"), KeyValue { enabled: false, ..KeyValue::new("b", "2") }]);
    assert!(create.headers[0].enabled && !create.headers[1].enabled);
    assert_eq!(create.body, RequestBody::Raw { content_type: "application/json".into(), text: "{\"n\":1}".into() });
    assert_eq!(create.auth, AuthConfig::Inherit, "not copied into every request");
    let effective = |path: &str| Inherited::of_request(&ws.1, &ItemPath::parse(path).unwrap()).unwrap().apply(&read(&ws, path)).auth;
    assert_eq!(effective("Shop- API/users/admin/create"), AuthConfig::Basic { username: "u".into(), password: "{{auth_password}}".into() });

    let login = read(&ws, "Shop- API/users/login");
    assert_eq!(login.params, [KeyValue::new("z", "1")]);
    assert_eq!(login.auth, AuthConfig::None);
    assert_eq!(login.body, RequestBody::Form { fields: vec![KeyValue::new("user", "a b"), KeyValue { enabled: false, ..KeyValue::new("old", "1") }] });

    assert_eq!(effective("Shop- API/me"), AuthConfig::Bearer { token: "{{tok}}".into() });
    assert_eq!(effective("Shop- API/users/login"), AuthConfig::None);
    assert_eq!(read(&ws, "Shop- API/keyed").auth, AuthConfig::ApiKey { key: "X-K".into(), value: "{{auth_key}}".into(), in_query: true });

    let env = CollectionEnvironments::open(&ws.1, "Shop- API").unwrap().load("Shop- API").unwrap();
    let secrets: Vec<_> = env.variables.iter().map(|v| (v.key.as_str(), v.value.as_str(), v.secret)).collect();
    assert_eq!(secrets, [("tok", "s", true), ("auth_password", "p", true), ("auth_key", "v", true)]);
    let shared = ws.1.read_folder_settings(&ItemPath::parse("Shop- API").unwrap()).unwrap();
    assert_eq!(shared.variables, [KeyValue::new("base", "http://a.test"), KeyValue { enabled: false, ..KeyValue::new("n", "5") }]);
    let settings = CollectionSettings::load_or_create(&ws.1, "Shop- API").unwrap();
    assert_eq!(settings.default_environment.as_deref(), Some("Shop- API"));
}

#[test]
fn import_keeps_the_last_of_a_repeated_variable() {
    let ws = temp_workspace("repeated");
    let mut json = collection("c", json!([]));
    json["variable"] = json!([{"key": "tok", "value": "first-value"}, {"key": "tok", "value": "second-value"}]);
    import_postman_v21(&json, &ws.1).unwrap();
    let env = CollectionEnvironments::open(&ws.1, "c").unwrap().load("c").unwrap();
    assert_eq!(env.variables.len(), 1);
    assert_eq!(env.vars()["tok"], "second-value");
}

#[test]
fn import_name_collision_gets_suffix() {
    let ws = temp_workspace("collision");
    let item = |url: &str| json!({"name": "get", "request": url});
    let json = collection("c", json!([item("http://a.test/1"), item("http://a.test/2"), {"name": "GET", "item": [item("http://a.test/3")]}]));
    assert_eq!(import_postman_v21(&json, &ws.1).unwrap().collection, "c");
    assert_eq!(read(&ws, "c/get").url, "http://a.test/1");
    assert_eq!(read(&ws, "c/get (2)").url, "http://a.test/2");
    assert_eq!(read(&ws, "c/GET (3)/get").url, "http://a.test/3");
    assert_eq!(import_postman_v21(&json, &ws.1).unwrap().collection, "c (2)");
    assert_eq!(read(&ws, "c (2)/get").url, "http://a.test/1");
    let reserved = collection("environments", json!([]));
    assert_eq!(import_postman_v21(&reserved, &ws.1).unwrap().collection, "environments (2)");
}

#[test]
fn import_not_v21_is_error() {
    let ws = temp_workspace("version");
    for json in [json!({}), json!({"info": {"name": "x", "schema": "https://schema.getpostman.com/json/collection/v1.0.0/"}, "item": []}), json!({"info": {"name": "x", "schema": SCHEMA}})] {
        assert!(import_postman_v21(&json, &ws.1).is_err(), "{json}");
    }
    assert_eq!(std::fs::read_dir(ws.1.root()).unwrap().count(), 0);
}

#[test]
fn import_unsupported_parts_are_noted() {
    let ws = temp_workspace("skipped");
    let json = collection("c", json!([
        {"name": "upload", "request": {"method": "POST", "url": "http://a.test/:id", "body": {"mode": "formdata", "formdata": [{"key": "a", "value": "1"}, {"key": "f", "type": "file", "src": "/C:/Users/me/private.png"}]}}},
        {"name": "gql", "request": {"method": "POST", "url": {"protocol": "https", "host": ["a", "test"], "path": ["g"]}, "body": {"mode": "graphql", "graphql": {"query": "{ a }", "variables": "{}"}}, "auth": {"type": "oauth2"}}},
        {"name": "odd", "request": {"method": "POST", "url": "http://a.test/o", "body": {"mode": "carrier-pigeon"}}},
        {"name": "empty"}
    ]));
    let summary = import_postman_v21(&json, &ws.1).unwrap();
    assert_eq!(summary.requests, 3);
    for needle in ["choose the file", "carrier-pigeon", "oauth2", "empty", ":id"] {
        assert!(summary.skipped.iter().any(|s| s.contains(needle)), "{needle}: {:?}", summary.skipped);
    }
    assert_eq!(read(&ws, "c/upload").body, RequestBody::Multipart { parts: vec![MultipartPart::text("a", "1"), MultipartPart::file("f", "")] });
    assert_eq!(read(&ws, "c/gql").url, "https://a.test/g");
    assert_eq!(read(&ws, "c/gql").body, RequestBody::Graphql { query: "{ a }".into(), variables: "{}".into(), operation_name: String::new() });
}

#[test]
fn path_variables_come_with_their_values() {
    let ws = temp_workspace("path-variables");
    let url = json!({"raw": "{{base}}/users/:id/:part/:token?q=1", "query": [{"key": "q", "value": "1"}], "variable": [
        {"key": "id", "value": "a%20b+c", "description": {"content": "the user", "type": "text/plain"}},
        {"id": "part", "value": "{{part}}"}, {"key": "token", "value": "live-path-token"}, {"key": "gone", "value": "x"}
    ]});
    let summary = import_postman_v21(&collection("c", json!([{"name": "get", "request": {"url": url}}])), &ws.1).unwrap();
    assert!(summary.skipped.is_empty(), "{:?}", summary.skipped);
    let doc = read(&ws, "c/get");
    assert_eq!(doc.url, "{{base}}/users/:id/:part/:token");
    let id = KeyValue { description: "the user".into(), ..KeyValue::new("id", "a b+c") };
    assert_eq!(doc.path_variables, [id, KeyValue::new("part", "{{part}}"), KeyValue::new("token", "{{token}}")]);
    assert!(!workspace_text(ws.1.root()).contains("live-path-token"));
}

#[test]
fn descriptions_and_the_order_of_the_file_are_kept() {
    let ws = temp_workspace("order");
    let request = |name: &str| json!({"name": name, "request": "http://a.test/x"});
    let mut json = collection("c", json!([
        request("zeta"),
        {"name": "middle", "description": {"content": "# Middle", "type": "text/markdown"}, "item": [request("two"), request("one"), request("two")]},
        {"name": "left out"},
        request("alpha"),
        {"name": "empty", "description": "Nothing yet", "item": []}
    ]));
    json["info"]["description"] = json!("About *this* API");
    import_postman_v21(&json, &ws.1).unwrap();
    fn names(nodes: &[TreeNode], out: &mut Vec<String>) {
        for node in nodes {
            match node {
                TreeNode::Folder { path, children } => {
                    out.push(format!("{path}/"));
                    names(children, out);
                }
                TreeNode::Request { path, .. } => out.push(path.to_string()),
            }
        }
    }
    let shown = || {
        let mut out = Vec::new();
        names(&ws.1.tree().unwrap(), &mut out);
        out
    };
    assert_eq!(shown(), ["c/", "c/zeta", "c/middle/", "c/middle/two", "c/middle/one", "c/middle/two (2)", "c/alpha", "c/empty/"]);
    let docs = |folder: &str| ws.1.read_folder_settings(&ItemPath::parse(folder).unwrap()).unwrap().docs;
    assert_eq!([docs("c"), docs("c/middle"), docs("c/empty")], ["About *this* API", "# Middle", "Nothing yet"]);
    let item = |path: &str| ItemPath::parse(path).unwrap();
    ws.1.rename(&item("c/zeta"), &item("c/beta")).unwrap();
    ws.1.write_request(&item("c/aaa"), &RequestDoc::default()).unwrap();
    assert_eq!(shown().iter().filter(|name| name.matches('/').count() == 1 && !name.ends_with('/')).collect::<Vec<_>>(), ["c/beta", "c/alpha", "c/aaa"]);
}

/// Every file of the workspace, as one text.
fn workspace_text(dir: &std::path::Path) -> String {
    std::fs::read_dir(dir).unwrap().flatten().map(|e| if e.path().is_dir() { workspace_text(&e.path()) } else { std::fs::read_to_string(e.path()).unwrap() }).collect()
}

#[test]
fn what_may_be_a_secret_never_reaches_a_workspace_file() {
    let ws = temp_workspace("literals");
    let bearer = |token: &str| json!({"type": "bearer", "bearer": [{"key": "token", "value": token}]});
    let mut json = collection("c", json!([{"name": "a", "auth": bearer("live-token-one"), "item": []}, {"name": "b", "auth": bearer("live-token-two"), "item": []}, {"name": "same", "auth": bearer("live-token-one"), "item": []}]));
    json["variable"] = json!([
        {"key": "region", "value": "eu"}, {"key": "typed", "value": "hidden-1", "type": "secret"}, {"key": "apiKey", "value": "hidden-2"},
        {"key": "x", "value": "hidden3A8f0c2b7d9e1f4a6"}, {"key": "db", "value": "https://me:hidden-4@db.test/x"}
    ]);
    import_postman_v21(&json, &ws.1).unwrap();
    let files = workspace_text(ws.1.root());
    assert!(!files.contains("hidden") && !files.contains("live-token"), "{files}");
    assert!(files.contains("\"eu\""));
    let vars = CollectionEnvironments::open(&ws.1, "c").unwrap().load("c").unwrap().vars();
    assert_eq!((vars["auth_token"].as_str(), vars["auth_token_2"].as_str(), vars["apiKey"].as_str()), ("live-token-one", "live-token-two", "hidden-2"));
    let auth = |folder: &str| ws.1.read_folder_settings(&ItemPath::parse(folder).unwrap()).unwrap().auth;
    assert_eq!(auth("c/same"), auth("c/a"));
}

#[test]
fn environment_file_becomes_an_environment_of_the_chosen_collection() {
    let ws = temp_workspace("environment");
    let mut collection_json = collection("shop", json!([]));
    collection_json["variable"] = json!([{"key": "base_url", "value": "http://default.test"}]);
    import_postman_v21(&collection_json, &ws.1).unwrap();
    let file = json!({
        "id": "1", "name": "Dev: EU", "_postman_variable_scope": "environment",
        "values": [
            {"key": "base_url", "value": "http://dev.test", "type": "default", "enabled": true},
            {"key": "token", "value": "live-token-value", "type": "secret", "enabled": true},
            {"key": "old", "value": "off-value", "enabled": false},
            {"key": " ", "value": "nameless"}
        ]
    });
    assert!(is_postman_environment(&file) && !is_postman_environment(&collection_json));
    let done = import_postman_environment(&file, &ws.1, "shop").unwrap();
    assert_eq!((done.environment.as_str(), done.variables, done.hidden.as_slice()), ("Dev- EU", 3, &["base_url".to_string()][..]));
    let default = || req_core::collection_settings::CollectionSettings::load_or_create(&ws.1, "shop").unwrap().default_environment;
    let before = default();
    let env = CollectionEnvironments::open(&ws.1, "shop").unwrap().load("Dev- EU").unwrap();
    assert!(env.variables.iter().all(|v| v.secret));
    assert_eq!((env.vars()["token"].as_str(), env.vars().contains_key("old")), ("live-token-value", false));
    let files = workspace_text(ws.1.root());
    for value in ["live-token-value", "http://dev.test", "off-value"] {
        assert!(!files.contains(value), "{value} is in the workspace");
    }
    assert_eq!(import_postman_environment(&file, &ws.1, "shop").unwrap().environment, "Dev- EU (2)");
    assert!(before.is_some() && default() == before, "one more environment leaves the default alone");
    // Into a collection without any: it is the default.
    std::fs::create_dir_all(ws.1.root().join("empty")).unwrap();
    import_postman_environment(&file, &ws.1, "empty").unwrap();
    assert_eq!(req_core::collection_settings::CollectionSettings::load_or_create(&ws.1, "empty").unwrap().default_environment.as_deref(), Some("Dev- EU"));
    assert!(import_postman_environment(&file, &ws.1, "missing").is_err());
    assert!(import_postman_environment(&collection_json, &ws.1, "shop").is_err());
}
