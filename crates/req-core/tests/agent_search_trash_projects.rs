//! What agents can look up: a text in all requests, what is in the trash, and the open projects. None of it tells anything
//! about a secret.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::chat;
use common::{Fixture, TOKEN, path, run, run_error};
use req_core::agent_environment_choice::AgentEnvironments;
use req_core::agent_call_trail::AgentCall;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::mcp_call_target::open_projects_for_agents;
use req_core::request_model::{KeyValue, RequestBody, RequestDoc};
use req_core::workspace_trash::move_to_trash;
use serde_json::{Value, json};

/// `shop/users/list` has the secret pasted into a header and, over two lines of other text, into the body.
fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 1);
    let doc = RequestDoc {
        url: "{{base}}/users".into(),
        params: vec![KeyValue::new("page", "1")],
        headers: vec![KeyValue::new("X-Pasted", TOKEN)],
        body: RequestBody::Raw { content_type: "text/plain".into(), text: format!("first line\nUser {TOKEN} end\nuserland") },
        docs: "Lists every user".into(),
        ..Default::default()
    };
    f.ws.write_request(&path("shop/users/list"), &doc).unwrap();
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders?user=1".into(), ..Default::default() }).unwrap();
    f
}

/// As an agent calls it: behind the check for guesses.
fn session(f: &Fixture, review: bool) -> ChatWriteSession {
    chat(f, review, &SharedJournal::default())
}

fn search(f: &Fixture, args: Value) -> Value {
    session(f, false).run("1", "search_requests", &args).unwrap_or_else(|error| panic!("{error:#}"))
}

fn places(found: &Value) -> Vec<(String, String)> {
    let text = |hit: &Value, key: &str| hit[key].as_str().unwrap().to_string();
    found["hits"].as_array().unwrap().iter().map(|hit| (text(hit, "path"), text(hit, "field"))).collect()
}

fn fields(found: &Value) -> Vec<String> {
    places(found).into_iter().map(|(_, field)| field).collect()
}

#[test]
fn a_text_is_found_with_its_place() {
    let f = shop();
    let found = search(&f, json!({"text": "user"}));
    assert_eq!(places(&found).iter().filter(|(path, _)| path == "shop/users/list").map(|(_, field)| field.as_str()).collect::<Vec<_>>(), ["url", "body", "body", "docs"]);
    assert_eq!(found["more"], false);
    let body = found["hits"].as_array().unwrap().iter().find(|hit| hit["field"] == "body").unwrap();
    assert_eq!((&body["line"], &body["snippet"]), (&json!(2), &json!("User {{token}} end")));

    assert_eq!(fields(&search(&f, json!({"text": "User", "match_case": true}))), ["body"]);
    assert_eq!(fields(&search(&f, json!({"text": "user", "whole_word": true, "path": "shop/users"}))), ["body", "docs"]);
    assert_eq!(places(&search(&f, json!({"text": "orders", "path": "shop/orders"}))), [("shop/orders".into(), "name".into()), ("shop/orders".into(), "url".into())]);
    assert!(places(&search(&f, json!({"text": "us.r"}))).is_empty(), "no regular expressions");
}

/// A folder is a hit of its own, found by its own name, before the requests.
#[test]
fn a_folder_is_found_by_its_name() {
    let f = shop();
    f.ws.write_request(&path("shop/status/v1/check"), &RequestDoc { url: "{{base}}/health".into(), ..Default::default() }).unwrap();
    f.ws.write_request(&path("shop/ping"), &RequestDoc { url: "{{base}}/status".into(), ..Default::default() }).unwrap();
    f.ws.create_folder(&path("shop/old status")).unwrap();
    let found = search(&f, json!({"text": "Status"}));
    let mut hits = places(&found);
    assert_eq!(hits.pop(), Some(("shop/ping".into(), "url".into())), "{found}");
    hits.sort();
    assert_eq!(hits, [("shop/old status".into(), "folder".into()), ("shop/status".into(), "folder".into())], "{found}");
    assert_eq!((&found["hits"][0]["line"], found["more"].as_bool()), (&json!(1), Some(false)));
    // A collection is one too; with `path` only what is there.
    assert_eq!(places(&search(&f, json!({"text": "shop"}))), [("shop".into(), "folder".into())]);
    assert_eq!(places(&search(&f, json!({"text": "status", "path": "shop/status"}))), [("shop/status".into(), "folder".into())]);
    assert!(places(&search(&f, json!({"text": "status", "path": "shop/users"}))).is_empty());
    assert_eq!(search(&f, json!({"text": "status", "limit": 1}))["more"], true);
    // What the app keeps beside the requests is no folder of theirs.
    assert!(places(&search(&f, json!({"text": "environments"}))).is_empty());
}

#[test]
fn a_piece_of_a_secret_in_the_name_of_a_folder_finds_nothing() {
    let f = shop();
    f.ws.create_folder(&path(&format!("shop/for {TOKEN}"))).unwrap();
    assert!(places(&search(&f, json!({"text": &TOKEN[..6]}))).is_empty());
    let found = search(&f, json!({"text": "for "}));
    assert!(!found.to_string().contains(TOKEN) && found["hits"][0]["snippet"] == "for {{token}}", "{found}");
}

#[test]
fn a_piece_of_a_secret_finds_nothing_and_a_whole_one_is_refused() {
    let f = shop();
    for piece in [&TOKEN[..6], &TOKEN[4..10], &TOKEN[8..], "9f8e", "tok-"] {
        let found = search(&f, json!({"text": piece}));
        assert_eq!(found, json!({"hits": [], "more": false}), "{piece}");
    }
    // Nor does the mark tell more than reading the request does.
    assert_eq!(fields(&search(&f, json!({"text": "{{token}}"}))), ["header", "body"]);
    let error = format!("{:#}", session(&f, false).run("1", "search_requests", &json!({"text": TOKEN})).unwrap_err());
    assert!(!error.contains(TOKEN) && error.contains("secret"), "{error}");
}

#[test]
fn a_piece_finds_nothing_in_a_proposed_request_either() {
    let f = shop();
    let chat = session(&f, true);
    chat.run("1", "save_request", &json!({"path": "shop/new", "request": {"url": "http://a.test/fresh"}})).unwrap();
    let found = |text: &str| chat.run("2", "search_requests", &json!({"text": text})).unwrap();
    assert_eq!(places(&found("fresh")), [("shop/new".into(), "url".into())], "what is staged is seen");
    assert!(places(&found(&TOKEN[..6])).is_empty(), "the review copy knows no secret, the search does");
}

#[test]
fn hits_are_limited_and_arguments_checked() {
    let f = shop();
    let found = search(&f, json!({"text": "user", "limit": 2}));
    assert_eq!((found["hits"].as_array().unwrap().len(), &found["more"]), (2, &json!(true)));
    let ctx = f.context(Caller::Mcp);
    for (args, word) in [(json!({"text": " "}), "text"), (json!({}), "text"), (json!({"text": "a", "limit": 0}), "limit"), (json!({"text": "a", "path": "shop/lost"}), "shop/lost"), (json!({"text": "a", "path": "shop/environments"}), "environment"), (json!({"text": "a", "match_case": "yes"}), "match_case")] {
        assert!(run_error(&ctx, "search_requests", args).contains(word), "{word}");
    }
    for n in 0..250 {
        f.ws.write_request(&path(&format!("many/r{n}")), &RequestDoc { docs: "needle".into(), ..Default::default() }).unwrap();
    }
    let count = |limit: Value| run(&ctx, "search_requests", json!({"text": "needle", "limit": limit}))["hits"].as_array().unwrap().len();
    assert_eq!((count(Value::Null), count(json!(1000))), (50, 200));
}

#[test]
fn the_trash_is_listed_with_ids_that_restore() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    assert_eq!(run(&ctx, "list_trash", json!({})), json!({"items": []}));
    move_to_trash(&f.ws, &path("shop/orders")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    move_to_trash(&f.ws, &path("shop/users")).unwrap();
    let listed = run(&ctx, "list_trash", json!({}));
    let kinds: Vec<_> = listed["items"].as_array().unwrap().iter().map(|item| (item["path"].as_str().unwrap(), item["kind"].as_str().unwrap())).collect();
    assert_eq!(kinds, [("shop/users", "folder"), ("shop/orders", "request")], "newest first");
    assert!(listed["items"][0]["deleted_at_ms"].as_u64().unwrap() > 1_700_000_000_000);
    run(&ctx, "restore_item", json!({"trash_id": listed["items"][1]["trash_id"]}));
    assert!(f.ws.exists(&path("shop/orders")));
}

#[test]
fn the_open_projects_have_the_names_the_project_argument_takes() {
    let (one, two) = (shop(), shop());
    let (root_one, root_two) = (one.dir.join("alpha"), two.dir.join(TOKEN));
    let open_at = |f: &Fixture, root: &std::path::Path| {
        std::fs::rename(f.ws.root(), root).unwrap();
        req_core::workspace_store::Workspace::open(root).unwrap().with_data_dir(&f.data_dir)
    };
    let (a, b) = (open_at(&one, &root_one), open_at(&two, &root_two));
    // The vault goes by the folder it is bound to, so the secret is stored again under the new one.
    let secret = req_core::environment_store::EnvVar::new("token", TOKEN);
    for ws in [&a, &b] {
        req_core::collection_environment_store::CollectionEnvironments::open(ws, "shop").unwrap().save(&req_core::environment_store::Environment { name: "dev".into(), variables: vec![secret.clone()], ..Default::default() }).unwrap();
    }
    let open = open_projects_for_agents([(a.clone(), AgentEnvironments::default()), (b, AgentEnvironments::default())], &[]);
    let ctx = ToolContext { workspace: a, agent: AgentCall::default().among_projects(open), ..one.context(Caller::Mcp) };
    assert_eq!(run(&ctx, "list_projects", json!({})), json!({"projects": [{"project": "alpha", "current": true}, {"project": "{{token}}", "current": false}]}));

    // The chat works in one project and is told of no other.
    let own = run(&one.context(Caller::Chat), "list_projects", json!({}));
    assert_eq!((own["projects"].as_array().unwrap().len(), &own["projects"][0]["current"]), (1, &json!(true)));
}
