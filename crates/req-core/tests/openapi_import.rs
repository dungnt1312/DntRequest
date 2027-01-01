//! OpenAPI files into a real temp workspace: what each operation becomes, and what a second import
//! does to requests the user edited.

mod common;

use common::{Fixture, path};
use req_core::folder_settings::Inherited;
use req_core::openapi_import::{OpenApiImport, apply_plan, earlier_imports, plan_import, read_spec};
use req_core::openapi_import_plan::{ChangeKind, OpenApiPlan};
use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use serde_json::{Value, json};

const PETSTORE: &str = include_str!("fixtures/openapi/petstore.json");
const CYCLIC: &str = include_str!("fixtures/openapi/cyclic-refs.json");
const ORDERS: &str = include_str!("fixtures/openapi/orders.yaml");
const SWAGGER: &str = include_str!("fixtures/openapi/swagger2.json");

fn plan(fixture: &Fixture, text: &str, into: Option<&str>) -> OpenApiPlan {
    plan_import(&fixture.ws, &read_spec(text).unwrap(), into).unwrap()
}

fn import(fixture: &Fixture, text: &str, into: Option<&str>) -> OpenApiImport {
    apply_plan(&fixture.ws, plan(fixture, text, into)).unwrap()
}

fn read(fixture: &Fixture, item: &str) -> RequestDoc {
    fixture.ws.read_request(&path(item)).unwrap()
}

fn json_body(doc: &RequestDoc) -> Value {
    match &doc.body {
        RequestBody::Raw { text, .. } => serde_json::from_str(text).unwrap(),
        other => panic!("{other:?}"),
    }
}

/// (kind, title) of everything a plan would do.
fn listed(plan: &OpenApiPlan) -> Vec<(ChangeKind, &str)> {
    plan.changes.iter().map(|c| (c.kind, c.title.as_str())).collect()
}

fn petstore_with(edit: impl FnOnce(&mut Value)) -> String {
    let mut json: Value = serde_json::from_str(PETSTORE).unwrap();
    edit(&mut json);
    json.to_string()
}

#[test]
fn operations_become_requests_in_folders_by_tag() {
    let fixture = Fixture::new();
    let done = import(&fixture, PETSTORE, None);
    assert_eq!((done.collection.as_str(), done.added, done.changed), ("Pet Store", 6, 0));

    let list = read(&fixture, "Pet Store/pets/List pets");
    assert_eq!((list.method.as_str(), list.url.as_str(), list.docs.as_str(), &list.auth), ("GET", "/pets", "All pets, page by page.", &AuthConfig::Inherit));
    assert_eq!(list.params[0], KeyValue { description: "Page size".into(), ..KeyValue::new("limit", "20") });
    assert_eq!(list.params[1], KeyValue { enabled: false, ..KeyValue::new("tag", "cat") }, "optional ones are not sent");
    assert_eq!(list.headers[0], KeyValue::new("X-Trace", "3fa85f64-5717-4562-b3fc-2c963f66afa6"));

    let create = json_body(&read(&fixture, "Pet Store/pets/Create a pet"));
    assert_eq!(create, json!({"name": "Tom", "born": "2025-01-31", "kind": "cat", "toys": [{"label": "string", "price": 2.5}]}), "no read-only id");
    assert_eq!(read(&fixture, "Pet Store/pets/Get pet").auth, AuthConfig::ApiKey { key: "X-Api-Key".into(), value: "{{api_key}}".into(), in_query: false });
    assert_eq!(read(&fixture, "Pet Store/pets/Upload ..-..-photo").body, RequestBody::Multipart { parts: vec![MultipartPart::text("caption", "string"), MultipartPart::file("file", "")] });
    let login = read(&fixture, "Pet Store/login");
    assert_eq!((login.auth.clone(), json_body(&login)), (AuthConfig::None, json!({"user": "string", "password": "{{password}}"})));
}

#[test]
fn servers_and_security_become_environments_with_empty_secrets() {
    let fixture = Fixture::new();
    import(&fixture, PETSTORE, None);
    let store = fixture.environments("Pet Store");
    assert_eq!(store.list().unwrap(), ["Local", "Production"]);
    let production = store.load("Production").unwrap();
    let rows: Vec<_> = production.variables.iter().map(|v| (v.key.as_str(), v.value.as_str(), v.secret)).collect();
    assert_eq!(rows, [("base_url", "https://eu.pets.example.com/v1", false), ("api_key", "", true), ("auth_token", "", true), ("password", "", true)]);
    assert!(fixture.trusted("Pet Store").allowed_hosts().is_empty(), "a file must not allow hosts");

    let item = path("Pet Store/pets/Delete pet");
    let inherited = Inherited::of_request(&fixture.ws, &item).unwrap();
    let doc = inherited.apply(&read(&fixture, item.as_str()));
    assert_eq!((doc.url.as_str(), doc.auth), ("{{base_url}}/pets/{{petId}}", AuthConfig::Bearer { token: "{{auth_token}}".into() }));
    assert_eq!(inherited.scope(None).vars()["petId"], "42");
}

#[test]
fn schemas_that_contain_themselves_end() {
    let fixture = Fixture::new();
    let preview = plan(&fixture, CYCLIC, None);
    assert!(preview.notes.iter().any(|n| n.contains("evil.example.com")), "{:?}", preview.notes);
    apply_plan(&fixture.ws, preview).unwrap();
    assert_eq!(json_body(&read(&fixture, "Tree/addNode")), json!({"name": "string", "children": []}));
    assert_eq!(json_body(&read(&fixture, "Tree/addPerson")), json!({"nick": "string", "employer": {"title": "string", "size": 3}}));
    assert_eq!(json_body(&read(&fixture, "Tree/loop")), json!({}));
    let RequestBody::Raw { text, .. } = read(&fixture, "Tree/wide").body else { panic!() };
    assert!(text.len() < 200_000, "{} bytes", text.len());
}

#[test]
fn yaml_with_merge_keys_and_number_keys_is_read() {
    let fixture = Fixture::new();
    let preview = plan(&fixture, ORDERS, None);
    assert!(preview.notes.iter().any(|n| n.contains("no host")) && preview.notes.iter().any(|n| n.contains("OAuth2")), "{:?}", preview.notes);
    apply_plan(&fixture.ws, preview).unwrap();
    let list = read(&fixture, "Orders API/Orders/listOrders");
    assert_eq!(list.params, [KeyValue { enabled: false, ..KeyValue::new("page", "1") }, KeyValue::new("api_key", "{{api_key}}")]);
    assert_eq!(list.auth, AuthConfig::None, "only the export asks for a sign-in");
    assert_eq!(read(&fixture, "Orders API/Orders/Place order").body, RequestBody::Form { fields: vec![KeyValue::new("sku", "A-1"), KeyValue::new("amount", "2")] });
    let export = path("Orders API/Export");
    assert_eq!(Inherited::of_request(&fixture.ws, &export).unwrap().apply(&read(&fixture, export.as_str())).auth, AuthConfig::Bearer { token: "{{oauth_access_token}}".into() });
    assert_eq!(fixture.environments("Orders API").load("default").unwrap().vars()["base_url"], "http://localhost/api");
}

#[test]
fn swagger_2_is_read_too() {
    let fixture = Fixture::new();
    import(&fixture, SWAGGER, None);
    let put = read(&fixture, "Old API/users/putUser");
    assert_eq!((put.url.as_str(), json_body(&put)), ("/users/{{id}}", json!({"mail": "user@example.com", "active": true})));
    assert_eq!(read(&fixture, "Old API/POST -upload").body, RequestBody::Multipart { parts: vec![MultipartPart::text("note", "hi"), MultipartPart::file("file", "")] });
    let env = fixture.environments("Old API").load("old.example.com").unwrap();
    assert_eq!(env.vars()["base_url"], "https://old.example.com/v2");
    assert_eq!(fixture.ws.read_folder_settings(&path("Old API")).unwrap().auth, AuthConfig::Basic { username: "{{auth_username}}".into(), password: "{{auth_password}}".into() });
}

#[test]
fn the_same_file_again_changes_nothing() {
    let fixture = Fixture::new();
    import(&fixture, PETSTORE, None);
    let file = read_spec(PETSTORE).unwrap();
    assert_eq!(earlier_imports(&fixture.ws, &file).unwrap(), ["Pet Store"]);
    let again = plan(&fixture, PETSTORE, Some("Pet Store"));
    assert_eq!((listed(&again), again.unchanged), (vec![], 6));
    assert_eq!(plan(&fixture, PETSTORE, None).collection, "Pet Store (2)");
    assert!(plan_import(&fixture.ws, &file, Some("shop")).is_err(), "not made by an import");
}

#[test]
fn an_update_keeps_what_the_user_edited_and_the_api_did_not_change() {
    let fixture = Fixture::new();
    import(&fixture, PETSTORE, None);
    let list = path("Pet Store/pets/List pets");
    let mut mine = read(&fixture, list.as_str());
    mine.params[0].value = "5".into();
    mine.docs = "my notes".into();
    mine.headers.push(KeyValue::new("X-Mine", "1"));
    fixture.ws.write_request(&list, &mine).unwrap();
    let store = fixture.environments("Pet Store");
    let mut local = store.load("Local").unwrap();
    local.variables[0].value = "http://localhost:9999/v1".into();
    local.variables[2].value = "my-live-token".into();
    store.save(&local).unwrap();

    let next = petstore_with(|json| {
        let get = &mut json["paths"]["/pets"]["get"];
        get["parameters"].as_array_mut().unwrap().retain(|p| p["name"] != "tag");
        get["parameters"].as_array_mut().unwrap().push(json!({"name": "sort", "in": "query", "schema": {"type": "string", "example": "name"}}));
        json["paths"]["/pets"]["post"]["requestBody"]["content"]["application/json"]["schema"] = json!({"type": "object", "properties": {"title": {"type": "string"}}});
        json["paths"]["/pets/{petId}"].as_object_mut().unwrap().remove("delete");
        json["paths"]["/owners"] = json!({"get": {"tags": ["owners"], "operationId": "listOwners"}});
        json["servers"][0]["url"] = json!("https://new.pets.example.com");
        json["servers"][1]["url"] = json!("http://localhost:7070/v1");
        // Renamed, found again by its operation id.
        let get_pet = json["paths"].as_object_mut().unwrap().remove("/pets/{petId}").unwrap();
        json["paths"]["/animals/{petId}"] = get_pet;
    });
    let preview = plan(&fixture, &next, Some("Pet Store"));
    assert_eq!(
        listed(&preview),
        [
            (ChangeKind::Setup, "Environment Production"),
            (ChangeKind::Changed, "pets/List pets"),
            (ChangeKind::Changed, "pets/Create a pet"),
            (ChangeKind::Added, "owners/listOwners"),
            (ChangeKind::Changed, "pets/Get pet"),
            (ChangeKind::Removed, "pets/Delete pet"),
        ]
    );
    assert!(!preview.changes[5].selected, "deleting has to be asked for");
    let done = apply_plan(&fixture.ws, preview).unwrap();
    assert_eq!((done.added, done.changed, done.removed), (1, 3, 0));

    let list = read(&fixture, "Pet Store/pets/List pets");
    let params: Vec<_> = list.params.iter().map(|p| (p.key.as_str(), p.value.as_str())).collect();
    assert_eq!((params, list.docs.as_str(), list.headers.len()), (vec![("limit", "5"), ("sort", "name")], "my notes", 2));
    assert_eq!(json_body(&read(&fixture, "Pet Store/pets/Create a pet")), json!({"title": "string"}));
    assert_eq!(read(&fixture, "Pet Store/pets/Get pet").url, "/animals/{{petId}}");
    assert!(fixture.ws.exists(&path("Pet Store/pets/Delete pet")));
    let store = fixture.environments("Pet Store");
    let local = store.load("Local").unwrap().vars();
    assert_eq!((local["base_url"].as_str(), local["auth_token"].as_str()), ("http://localhost:9999/v1", "my-live-token"));
    assert_eq!(store.load("Production").unwrap().vars()["base_url"], "https://new.pets.example.com");
}

#[test]
fn removed_operations_go_to_the_trash_when_ticked_and_deleted_ones_stay_away() {
    let fixture = Fixture::new();
    import(&fixture, PETSTORE, None);
    fixture.ws.delete(&path("Pet Store/login")).unwrap();
    let next = petstore_with(|json| {
        json["paths"]["/pets/{petId}"].as_object_mut().unwrap().remove("delete");
    });
    let mut preview = plan(&fixture, &next, Some("Pet Store"));
    assert_eq!(listed(&preview), [(ChangeKind::Deleted, "login"), (ChangeKind::Removed, "pets/Delete pet")]);
    assert!(!preview.changes[0].selected);
    preview.changes[1].selected = true;
    let done = apply_plan(&fixture.ws, preview).unwrap();
    assert_eq!((done.added, done.removed), (0, 1));
    assert!(!fixture.ws.exists(&path("Pet Store/pets/Delete pet")) && !fixture.ws.exists(&path("Pet Store/login")));
    assert_eq!(listed(&plan(&fixture, &next, Some("Pet Store"))), [(ChangeKind::Deleted, "login")]);
}

#[test]
fn a_request_edited_after_the_preview_is_left_alone() {
    let fixture = Fixture::new();
    import(&fixture, PETSTORE, None);
    let next = petstore_with(|json| json["paths"]["/pets"]["get"]["description"] = json!("New text"));
    let preview = plan(&fixture, &next, Some("Pet Store"));
    let mut mine = read(&fixture, "Pet Store/pets/List pets");
    mine.method = "POST".into();
    fixture.ws.write_request(&path("Pet Store/pets/List pets"), &mine).unwrap();
    let done = apply_plan(&fixture.ws, preview).unwrap();
    assert_eq!((done.changed, done.kept), (0, vec!["Pet Store/pets/List pets".to_string()]));
    assert_eq!(read(&fixture, "Pet Store/pets/List pets").method, "POST");
}

#[test]
fn hostile_names_stay_inside_the_collection() {
    let fixture = Fixture::new();
    let spec = json!({"openapi": "3.0.0", "info": {"title": "../../outside"}, "paths": {
        "/a": {"get": {"tags": ["..\\..\\up"], "summary": "C:\\Windows\\x"}, "post": {"tags": ["ENVIRO~1"], "summary": "nul"}}
    }});
    let done = import(&fixture, &spec.to_string(), None);
    assert_eq!((done.collection.as_str(), done.added), ("..-..-outside", 2));
    assert_eq!(std::fs::read_dir(&fixture.dir).unwrap().count(), 2, "workspace and data only");
    // A hand-edited record cannot point elsewhere either.
    let state = fixture.ws.root().join("..-..-outside/openapi-import.json");
    let text = std::fs::read_to_string(&state).unwrap().replace("\"item\": \"", "\"item\": \"../../shop/");
    std::fs::write(&state, text).unwrap();
    let again = plan(&fixture, &spec.to_string(), Some("..-..-outside"));
    assert!(again.changes.iter().all(|c| !c.title.contains("../")), "{:?}", listed(&again));
}

#[test]
fn a_large_api_is_quick_and_other_files_are_refused() {
    let fixture = Fixture::new();
    let mut paths = serde_json::Map::new();
    for n in 0..150 {
        paths.insert(format!("/r{n}/{{id}}"), json!({"get": {"tags": [format!("t{}", n % 9)], "summary": "Same name", "parameters": [{"name": "id", "in": "path"}]}}));
    }
    let spec = json!({"openapi": "3.0.0", "info": {"title": "Big"}, "paths": paths}).to_string();
    let started = std::time::Instant::now();
    assert_eq!(import(&fixture, &spec, None).added, 150);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    eprintln!("150 operations: {:?}", started.elapsed());
    for bad in ["", "hello", "{\"openapi\": \"4.0\", \"paths\": {}}", "{\"swagger\": \"1.2\", \"paths\": {}}", "[1, 2", "a: b: c"] {
        assert!(read_spec(bad).is_err(), "{bad}");
    }
}
