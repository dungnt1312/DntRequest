//! Insomnia, HAR, `.http` and Bruno: what is taken over, what is listed as skipped, and that no
//! credential of a file ends up in the workspace folder.

mod common;

use common::{Fixture, path};
use req_core::import_file::{ImportFile, import_foreign, recognise};
use req_core::postman_collection_import::ImportSummary;
use req_core::request_model::{AuthConfig, KeyValue, PartKind, RequestBody, RequestDoc};
use std::path::{Path, PathBuf};

fn fixture_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/import").join(name)
}

fn import_path(fixture: &Fixture, file: &Path) -> (&'static str, ImportSummary) {
    let ImportFile::Collection(foreign) = recognise(file).unwrap() else { panic!("not a collection") };
    let format = foreign.format();
    (format, import_foreign(&fixture.ws, foreign).unwrap())
}

fn import(fixture: &Fixture, name: &str) -> (&'static str, ImportSummary) {
    import_path(fixture, &fixture_file(name))
}

fn doc(fixture: &Fixture, item: &str) -> RequestDoc {
    fixture.ws.read_request(&path(item)).unwrap()
}

fn secret(fixture: &Fixture, collection: &str, environment: &str, key: &str) -> String {
    let env = fixture.environments(collection).load(environment).unwrap();
    let var = env.variables.iter().find(|v| v.key == key).unwrap_or_else(|| panic!("no {key} in {:?}", env.variables));
    assert!(var.secret, "{key} is a secret");
    var.value.clone()
}

/// Every file below `dir`, as text.
fn all_text(dir: &Path) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            out.push_str(&all_text(&entry.path()));
        } else {
            out.push_str(&String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap()));
        }
    }
    out
}

fn assert_not_on_disk(fixture: &Fixture, summary: &ImportSummary, values: &[&str]) {
    let text = all_text(fixture.ws.root());
    for value in values {
        assert!(!text.contains(value), "{value} is in the workspace");
        assert!(!summary.skipped.join("\n").contains(value), "{value} is in the report");
    }
}

fn has(summary: &ImportSummary, part: &str) {
    assert!(summary.skipped.iter().any(|line| line.contains(part)), "{part}: {:?}", summary.skipped);
}

#[test]
fn insomnia() {
    let fixture = Fixture::new();
    let (format, summary) = import(&fixture, "insomnia.json");
    assert_eq!((format, summary.requests), ("Insomnia", 3));
    let name = summary.collection.clone();
    let folder = std::fs::read_dir(fixture.ws.root().join(&name)).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().file_name().into_string().unwrap();
    assert!(!folder.contains('/') && !fixture.ws.root().parent().unwrap().join("escape").exists());
    let list = doc(&fixture, &format!("{name}/{folder}/List"));
    assert_eq!((list.method.as_str(), list.url.as_str()), ("GET", "{{base_url}}/items"));
    assert_eq!(list.params, [KeyValue::new("x", "1"), KeyValue::new("page", "{{paging.first}}"), KeyValue { enabled: false, ..KeyValue::new("off", "1") }]);
    assert!(matches!(&list.auth, AuthConfig::Bearer { token } if token.starts_with("{{")), "{:?}", list.auth);
    let RequestBody::Multipart { parts } = doc(&fixture, &format!("{name}/Upload")).body else { panic!() };
    assert_eq!((parts[1].kind, parts[1].value.as_str()), (PartKind::File, ""));
    assert_eq!(secret(&fixture, &name, "Prod", "api_token"), "insomnia-env-token");
    let prod = fixture.environments(&name).load("Prod").unwrap();
    assert!(prod.variables.iter().any(|v| v.key == "paging.first" && v.value == "1"), "the base's values are below its own");
    for part in ["script", "oauth2", "template tags", "Live", "choose the files"] {
        has(&summary, part);
    }
    assert_not_on_disk(&fixture, &summary, &["insomnia-key-1", "insomnia-token-1", "insomnia-env-token", "private"]);
}

#[test]
fn har() {
    let fixture = Fixture::new();
    let (format, summary) = import(&fixture, "recorded.har");
    assert_eq!((format, summary.requests), ("HAR", 2));
    let name = &summary.collection;
    let tree = fixture.ws.tree().unwrap();
    let text = format!("{tree:?}");
    assert!(text.contains("api.test") && text.contains("auth.test"), "{text}");
    let on_disk = all_text(fixture.ws.root());
    assert!(on_disk.contains("X-Client") && on_disk.contains("me@a.test") && !on_disk.contains("User-Agent") && !on_disk.contains("sec-fetch"), "{on_disk}");
    for part in ["1 repeated", "1 pictures", "Cookie", "Not an HTTP request"] {
        has(&summary, part);
    }
    assert_not_on_disk(&fixture, &summary, &["har-query-token", "har-cookie-1", "har-bearer-1", "har-password-1", "secret-blob-id"]);
    let environments = fixture.environments(name);
    let kept: Vec<String> = environments.list().unwrap().iter().flat_map(|e| environments.load(e).unwrap().variables).map(|v| v.value).collect();
    for value in ["har-query-token", "har-bearer-1", "har-password-1"] {
        assert!(kept.iter().any(|v| v == value), "{value} is in the vault: {kept:?}");
    }
    assert!(!kept.iter().any(|v| v.contains("har-cookie-1")), "cookies are dropped, not kept");
}

#[test]
fn http_file() {
    let fixture = Fixture::new();
    let (format, summary) = import(&fixture, "calls.http");
    assert_eq!((format, summary.collection.as_str(), summary.requests), ("HTTP file", "calls", 4));
    let list = doc(&fixture, "calls/List items");
    assert_eq!((list.url.as_str(), &list.params), ("{{base}}/items", &vec![KeyValue::new("page", "1"), KeyValue::new("size", "20")]));
    assert_eq!((list.auth, list.headers), (AuthConfig::Bearer { token: "{{token}}".into() }, vec![KeyValue::new("X-Team", "web")]));
    let create = doc(&fixture, "calls/create");
    assert_eq!(create.body, RequestBody::Raw { content_type: "application/json".into(), text: "{\n  \"note\": \"a # b\"\n}".into() });
    assert!(matches!(&create.auth, AuthConfig::Basic { username, password } if username == "me" && password.starts_with("{{")), "{:?}", create.auth);
    assert_eq!(doc(&fixture, "calls/GET plain").method, "GET");
    for part in ["create: its script", "create: the setting @no-redirect", "From a file: its body comes from a file"] {
        has(&summary, part);
    }
    assert_not_on_disk(&fixture, &summary, &["http-file-token", "http-file-pass"]);
}

#[test]
fn bruno() {
    let fixture = Fixture::new();
    let (format, summary) = import(&fixture, "bruno");
    assert_eq!((format, summary.collection.as_str(), summary.requests), ("Bruno", "Bruno Shop", 2));
    let user = doc(&fixture, "Bruno Shop/users/Get user");
    assert_eq!((user.url.as_str(), user.auth), ("{{base}}/users/7", AuthConfig::Inherit));
    assert_eq!(user.params, [KeyValue::new("full", "1"), KeyValue { enabled: false, ..KeyValue::new("old", "2") }]);
    let create = doc(&fixture, "Bruno Shop/Create");
    assert_eq!(create.body, RequestBody::Raw { content_type: "application/json".into(), text: "{\n  \"name\": \"Tom\",\n  \"nested\": {\n    \"a\": 1\n  }\n}".into() });
    let shared = fixture.ws.read_folder_settings(&path("Bruno Shop")).unwrap();
    assert_eq!((shared.auth, shared.headers), (AuthConfig::Bearer { token: "{{token}}".into() }, vec![KeyValue::new("X-Team", "web")]));
    assert_eq!(secret(&fixture, "Bruno Shop", "Dev", "token"), "");
    assert_eq!(secret(&fixture, "Bruno Shop", "Dev", "api_password"), "bruno-env-pass");
    has(&summary, "Get user: its scripts");
    has(&summary, "Create: its tests");
    assert_not_on_disk(&fixture, &summary, &["bruno-env-pass", "bruno-typed-pass", "evil.test"]);
}

#[test]
fn what_is_no_collection_is_refused_and_leaves_nothing() {
    let fixture = Fixture::new();
    let dir = fixture.dir.join("files");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(recognise(&dir).is_err_and(|e| e.to_string().contains("bruno.json")));
    for (name, text) in [("a.json", "{}"), ("b.json", "{\"_type\":\"export\",\"resources\":[]}"), ("c.txt", "hello"), ("d.json", "{\"log\":")] {
        std::fs::write(dir.join(name), text).unwrap();
        assert!(recognise(&dir.join(name)).is_err(), "{name}");
    }
    assert_eq!(fixture.ws.tree().unwrap().len(), 1, "only the collection of the fixture");
}
