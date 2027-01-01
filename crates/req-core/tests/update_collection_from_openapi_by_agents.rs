//! `import_collection` with `update`: a newer API description brings the collection it came from up to date, behind the
//! same questions, review and undo as every other write. Real MCP server, vault and files.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{Told, chat, details, files, lines, over_mcp};
use common::{Fixture, TOKEN, path};
use req_core::caller_policy::Access;
use req_core::chat_write_session::SharedJournal;
use req_core::collection_settings::CollectionSettings;
use serde_json::{Value, json};

const TOOL: &str = "import_collection";

fn operation(summary: &str) -> Value {
    json!({"summary": summary, "responses": {}})
}

fn spec() -> Value {
    json!({
        "openapi": "3.0.0", "info": {"title": "Pets", "version": "1"}, "servers": [{"url": "https://pets.test", "description": "Main"}],
        "paths": {"/pets": {"get": operation("All pets")}, "/pets/new": {"post": operation("Add pet")}, "/old": {"get": operation("Old one")}}
    })
}

/// One request new, one changed, one gone.
fn newer() -> Value {
    let mut spec = spec();
    spec["paths"]["/pets"]["get"]["parameters"] = json!([{"name": "limit", "in": "query", "required": true, "schema": {"type": "integer", "example": 7}}]);
    spec["paths"]["/pets/{id}"] = json!({"get": {"summary": "One pet", "tags": ["single"], "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string", "example": "p1"}}], "responses": {}}});
    spec["paths"].as_object_mut().unwrap().remove("/old");
    spec
}

fn update(text: &Value) -> Value {
    json!({"text": text.to_string(), "update": "Pets"})
}

fn allowed(f: &Fixture, args: &Value) -> Told {
    over_mcp(f, Access::Allow, || true, TOOL, args)
}

fn answer(told: &Told) -> Value {
    serde_json::from_str(&told.text).unwrap_or_else(|_| panic!("{}", told.text))
}

fn pets() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    let told = allowed(&f, &json!({"text": spec().to_string()}));
    assert!(!told.failed, "{}", told.text);
    f
}

fn edit(f: &Fixture, at: &str, change: impl FnOnce(&mut req_core::request_model::RequestDoc)) {
    let mut doc = f.ws.read_request(&path(at)).unwrap();
    change(&mut doc);
    f.ws.write_request(&path(at), &doc).unwrap();
}

#[test]
fn what_is_new_is_added_and_what_the_user_did_stays() {
    let f = pets();
    edit(&f, "Pets/All pets", |doc| doc.docs = "mine".into());
    edit(&f, "Pets/Old one", |doc| doc.docs = "mine".into());
    f.ws.delete(&path("Pets/Add pet")).unwrap();
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &update(&newer()));
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    let (lines, details) = (lines(&told.asked[0]), details(&told.asked[0]));
    for part in ["Updates: collection Pets from the OpenAPI file of Pets: 1 request new, 1 changed, 0 as they are", "Overwrites: 1 existing request: Pets/All pets", "Not in the API: 1 request, which stay: Pets/Old one"] {
        assert!(lines.contains(part), "{part}: {lines}");
    }
    assert!(details.contains("Pets/single/One pet") && !lines.contains("Goes to: 1 request would"), "{lines}{details}");
    let out = answer(&told);
    assert_eq!((&out["added"], &out["changed"], &out["no_longer_in_the_api"], &out["deleted_by_the_user"]), (&json!(["Pets/single/One pet"]), &json!(["Pets/All pets"]), &json!(["Pets/Old one"]), &json!(["Pets/Add pet"])), "{out}");
    let all = f.ws.read_request(&path("Pets/All pets")).unwrap();
    assert!(all.docs == "mine" && all.params.iter().any(|row| row.key == "limit" && row.value == "7"), "{all:?}");
    assert!(f.ws.exists(&path("Pets/Old one")) && !f.ws.exists(&path("Pets/Add pet")));

    // Once more: nothing is left to do, and what is open is told again.
    let before = files(&f);
    let again = answer(&allowed(&f, &update(&newer())));
    assert_eq!((&again["added"], &again["unchanged"], &again["no_longer_in_the_api"], &again["deleted_by_the_user"]), (&json!([]), &json!(2), &json!(["Pets/Old one"]), &json!(["Pets/Add pet"])), "{again}");
    assert!(files(&f) == before);
}

#[test]
fn another_server_is_asked_about_in_every_setting() {
    let f = pets();
    let mut moved = newer();
    moved["servers"][0]["url"] = json!("https://other.test");
    let before = files(&f);
    let told = over_mcp(&f, Access::Allow, || false, TOOL, &update(&moved));
    assert!(told.failed && told.asked.len() == 1 && files(&f) == before, "{}", told.text);
    let shown = lines(&told.asked[0]);
    assert!(shown.contains("! Goes to: 3 requests would go to https://other.test instead of https://pets.test") && shown.contains("Environment: Main: base_url"), "{shown}");
    let told = allowed(&f, &update(&moved));
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    let main = f.environments("Pets").load("Main").unwrap();
    assert!(main.variables.iter().any(|v| v.key == "base_url" && v.value == "https://other.test" && !v.secret));
    // Where only new requests go, nobody is asked.
    assert!(allowed(&pets(), &update(&newer())).asked.is_empty());
}

#[test]
fn a_secret_keeps_its_value_and_new_ones_are_empty() {
    let f = pets();
    let store = f.environments("Pets");
    let mut main = store.load("Main").unwrap();
    main.variables.iter_mut().find(|v| v.key == "base_url").unwrap().secret = true;
    store.save(&main).unwrap();
    let mut next = newer();
    next["servers"] = json!([{"url": "https://other.test", "description": "Main"}, {"url": "https://second.test", "description": "Second"}]);
    next["components"] = json!({"securitySchemes": {"key": {"type": "apiKey", "in": "header", "name": "X-Key"}}});
    next["security"] = json!([{"key": []}]);
    let told = allowed(&f, &update(&next));
    assert!(!told.failed, "{}", told.text);
    let out = answer(&told);
    assert!(out["notes"].to_string().contains("base_url of environment Main is a secret") && out["secrets_without_a_value"].as_array().unwrap().len() == 1, "{out}");
    let (main, second) = (f.environments("Pets").load("Main").unwrap(), f.environments("Pets").load("Second").unwrap());
    let base = main.variables.iter().find(|v| v.key == "base_url").unwrap();
    assert!(base.secret && base.value == "https://pets.test");
    let secret = out["secrets_without_a_value"][0].as_str().unwrap();
    assert!([&main, &second].iter().all(|env| env.variables.iter().any(|v| v.key == secret && v.secret && v.value.is_empty())), "{out}");
    assert_eq!(CollectionSettings::load_or_create(&f.ws, "Pets").unwrap().default_environment.as_deref(), Some("Main"));
    assert!(f.trusted("Pets").allowed_hosts().is_empty(), "a file allows no host");
}

#[test]
fn the_chat_reviews_and_undoes_the_whole_update() {
    for review in [true, false] {
        let f = pets();
        let before = files(&f);
        let journal = SharedJournal::default();
        let session = chat(&f, review, &journal);
        let mut next = newer();
        next["servers"] = json!([{"url": "https://pets.test", "description": "Main"}, {"url": "https://second.test", "description": "Second"}]);
        let out = session.run("1", TOOL, &update(&next)).unwrap();
        assert_eq!(out["added"], json!(["Pets/single/One pet"]), "{out}");
        if review {
            assert!(files(&f) == before && lines(&journal.lock().unwrap().find(1, "1").unwrap().summary).contains("Updates: collection Pets"));
            // Later calls see it; another update waits for the user.
            assert!(session.run("2", "read_request", &json!({"path": "Pets/single/One pet"})).is_ok());
            let error = format!("{:#}", session.run("3", TOOL, &update(&next)).unwrap_err());
            assert!(error.contains("wait for the user's review"), "{error}");
            let (_, errors) = journal.lock().unwrap().apply_all(&f.ws);
            assert!(errors.is_empty(), "{errors:?}");
        }
        assert!(f.ws.exists(&path("Pets/single/One pet")) && f.environments("Pets").list().unwrap() == ["Main", "Second"]);
        let report = journal.lock().unwrap().undo_turn(1, &f.ws);
        assert!(report.skipped.is_empty(), "{report:?}");
        let now = files(&f);
        let differ: Vec<_> = before.keys().chain(now.keys()).filter(|name| before.get(*name) != now.get(*name)).collect();
        assert!(differ.is_empty(), "review {review}: {differ:?}");
    }
}

#[test]
fn what_is_no_update_is_refused() {
    let f = pets();
    let before = files(&f);
    let escaped: String = TOKEN.chars().map(|c| format!("\\u{:04x}", c as u32)).collect();
    let mut guess = newer();
    guess["paths"]["/pets"]["get"]["description"] = json!("MARK");
    let cases = [
        (json!({"text": newer().to_string(), "update": "shop"}), "was not imported from an OpenAPI file"),
        (json!({"text": newer().to_string(), "update": "nothing"}), "collection not found"),
        (json!({"text": newer().to_string(), "update": "Pets", "name": "x"}), "stands alone"),
        (json!({"text": "curl https://a.test", "update": "Pets"}), ""),
        (json!({"text": guess.to_string().replace("MARK", &escaped), "update": "Pets"}), "Refused"),
    ];
    for (args, why) in cases {
        let told = allowed(&f, &args);
        assert!(told.failed && told.text.contains(why) && !told.text.contains(TOKEN), "{why}: {}", told.text);
        assert!(files(&f) == before, "{why}");
    }
}

#[test]
fn a_file_of_another_api_is_pointed_out() {
    let f = pets();
    let mut other = newer();
    other["info"]["title"] = json!("Birds");
    let told = over_mcp(&f, Access::Ask, || false, TOOL, &update(&other));
    assert!(lines(&told.asked[0]).contains("! Another API: the collection was imported from Pets, this file is Birds"), "{}", lines(&told.asked[0]));
}
