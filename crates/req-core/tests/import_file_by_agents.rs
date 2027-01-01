//! `import_collection` with `file`: a file of a collection folder is read by the app, so it may be large; the agent gets
//! no other file this way, and a short answer. Real MCP server, vault and files.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, details, files, lines, over_mcp};
use common::{Fixture, TOKEN, contains, path};
use mcp_common::{Agent, Server};
use req_core::caller_policy::Access;
use req_core::chat_write_session::SharedJournal;
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const TOOL: &str = "import_collection";
const LITERAL: &str = "literal-credential-71a9";

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f
}

fn put(f: &Fixture, rel: &str, text: &str) {
    let file = f.ws.root().join(rel);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// More than fits into a call.
fn large(requests: usize) -> String {
    let request = |n: usize| json!({"name": format!("r{n}"), "request": {"method": "POST", "url": format!("https://pets.test/{n}"), "body": {"mode": "raw", "raw": "x".repeat(2_000)}, "header": [{"key": "X-Api-Key", "value": LITERAL}]}});
    json!({"info": {"name": "big", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}, "item": (0..requests).map(request).collect::<Vec<_>>()}).to_string()
}

#[test]
fn a_large_file_is_imported_with_a_short_answer() {
    let f = shop();
    let text = large(600);
    assert!(text.len() > 1024 * 1024);
    put(&f, "shop/files/big.json", &text);
    let told = over_mcp(&f, Access::Ask, || true, TOOL, &json!({"file": "shop/files/big.json"}));
    assert!(!told.failed && told.asked.len() == 1, "{}", told.text);
    assert!(lines(&told.asked[0]).contains("New collection: big, from Postman: 600 requests"));
    let out: Value = serde_json::from_str(&told.text).unwrap();
    assert_eq!((out["requests"].as_array().unwrap().len(), &out["only_the_first_listed_of"]["requests"]), (100, &json!(600)));
    assert!(told.text.len() < 30_000 && !told.text.contains(LITERAL), "{} bytes", told.text.len());
    assert!(f.ws.exists(&path("big/r599")));
    put(&f, "shop/files/more.json", &large(2_001).replace(LITERAL, "{{key}}"));
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &json!({"file": "shop/files/more.json"}));
    assert!(told.failed && told.text.contains("at most 2000"), "{}", told.text);
}

#[test]
fn only_files_of_a_collection_are_read() {
    let f = shop();
    let curl = "curl https://a.test";
    for rel in ["shop/.hidden/a.txt", "shop/.env", "notes/a.txt", "a.txt"] {
        put(&f, rel, curl);
    }
    put(&f, "shop/a.txt", curl);
    let outside = f.dir.join("outside.txt");
    std::fs::write(&outside, curl).unwrap();
    let before = files(&f);
    for (args, why) in [
        (json!({"file": "shop/.hidden/a.txt"}), "hidden"),
        (json!({"file": "shop/.env"}), "hidden"),
        (json!({"file": "notes/a.txt"}), "folder of a collection"),
        (json!({"file": "a.txt"}), "folder of a collection"),
        (json!({"file": "shop/../a.txt"}), "inside the workspace"),
        (json!({"file": outside.display().to_string()}), "inside the workspace"),
        (json!({"file": "shop"}), "not a file"),
        (json!({"file": "shop/missing.txt"}), "not found"),
        (json!({"file": "shop/a.txt", "text": curl}), "not both"),
        (json!({"file": 7}), "file"),
    ] {
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
        assert!(told.failed && told.text.contains(why), "{args}: {}", told.text);
        assert!(files(&f) == before, "{args}");
    }
    assert!(!over_mcp(&f, Access::Allow, || true, TOOL, &json!({"file": "shop/a.txt", "name": "from file"})).failed);
    assert!(f.ws.exists(&path("from file")));
}

/// A junction needs no right, unlike a symbolic link.
#[cfg(windows)]
fn junction(link: &std::path::Path, to: &std::path::Path) {
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([link, to].map(|path| path.display().to_string().replace('/', "\\"))).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
}

/// The path is judged by where it leads, not by how it is written.
#[cfg(windows)]
#[test]
fn no_link_and_no_spelling_leads_out_of_the_collection() {
    let f = shop();
    let curl = "curl https://a.test";
    let outside = f.dir.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("a.txt"), curl).unwrap();
    // It even looks like a collection.
    std::fs::write(outside.join("collection.json"), "{}").unwrap();
    for rel in ["shop/a.txt", "shop/.hidden/a.txt", "notes/a.txt", "billing/collection.json", "billing/a.txt", ".git/collection.json", ".git/a.txt"] {
        put(&f, rel, if rel.ends_with(".json") { "{}" } else { curl });
    }
    let root = f.ws.root();
    junction(&root.join("shop/out"), &outside);
    junction(&root.join("linked"), &outside);
    junction(&root.join("shop/billing"), &root.join("billing"));
    junction(&root.join("shop/notes"), &root.join("notes"));
    junction(&root.join("shop/visible"), &root.join("shop/.hidden"));
    for (file, why) in [
        ("shop/out/a.txt", "outside the workspace"),
        ("linked/a.txt", "outside the workspace"),
        ("shop/billing/a.txt", "own collection folder"),
        ("shop/notes/a.txt", "own collection folder"),
        ("shop/visible/a.txt", "hidden"),
        (".git/a.txt", "hidden"),
        ("shop/../billing/a.txt", "inside the workspace"),
        ("shop\\..\\..\\outside\\a.txt", "inside the workspace"),
        ("./../outside/a.txt", "inside the workspace"),
        ("/shop/a.txt", "inside the workspace"),
        ("\\\\localhost\\share\\a.txt", "inside the workspace"),
        ("shop/a.txt:stream", "inside the workspace"),
    ] {
        for args in [json!({"file": file}), json!({"file": file, "update": "shop"})] {
            let told = over_mcp(&f, Access::Allow, || true, TOOL, &args);
            assert!(told.failed && told.text.contains(why), "{args}: {}", told.text);
        }
    }
    assert!(!f.ws.exists(&path("cURL import")));
    assert!(!over_mcp(&f, Access::Allow, || true, TOOL, &json!({"file": ".\\shop\\a.txt"})).failed, "the same file, written another way");
    // The junctions are taken away, not what they lead to.
    ["shop/out", "linked", "shop/billing", "shop/notes", "shop/visible"].iter().for_each(|link| std::fs::remove_dir(root.join(link)).unwrap());
}

/// The agent hears which requests came of the file, and nothing about one that is no API description; the log keeps
/// neither. Only the user sees, in the question, what would be written.
#[test]
fn the_content_of_the_file_is_not_repeated() {
    const WORDS: &str = "words-of-the-file-5520";
    let f = shop();
    put(&f, "shop/notes.txt", &format!("{WORDS}: [unclosed\n  {WORDS}"));
    put(&f, "shop/list.json", &json!({"key": WORDS}).to_string());
    put(&f, "shop/api.json", &json!({"info": {"name": "Api", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}, "item": [{"name": "one", "request": {"method": "POST", "url": "https://pets.test/1", "description": WORDS, "header": [{"key": "X-Note", "value": WORDS}], "body": {"mode": "raw", "raw": WORDS}}}]}).to_string());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        true
    });
    let permissions = McpPermissions { write: Access::Ask, ..Default::default() };
    let server = Server::start_with(&f, McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") }, |ctx| ctx);
    let agent = Agent::connect(&server, json!({"name": "probe"}));
    for file in ["shop/notes.txt", "shop/list.json"] {
        let (text, failed) = agent.call(TOOL, json!({"file": file}));
        assert!(failed && !text.contains(WORDS), "{text}");
        let question = asked.lock().unwrap().pop().unwrap();
        assert!(!format!("{question:?}").contains(WORDS), "{question:?}");
    }
    let (text, failed) = agent.call(TOOL, json!({"file": "shop/api.json"}));
    assert!(!failed && text.contains("https://pets.test/1") && !text.contains(WORDS), "{text}");
    let question = asked.lock().unwrap().pop().unwrap();
    assert!(!question.action.contains(WORDS) && !lines(&question.summary).contains(WORDS) && details(&question.summary).contains(WORDS), "{question:?}");
    assert!(server.bytes_of_the_log(&f).iter().all(|bytes| !contains(bytes, WORDS)));
}

#[test]
fn a_secret_in_the_file_is_a_guess() {
    let f = shop();
    let (start, end) = TOKEN.split_at(TOKEN.len() / 2);
    for text in [format!("curl https://a.test -d {TOKEN}"), format!("curl https://a.test -d {start}''{end}")] {
        put(&f, "shop/a.txt", &text);
        let told = over_mcp(&f, Access::Allow, || true, TOOL, &json!({"file": "shop/a.txt"}));
        assert!(told.failed && told.text.contains("Refused") && told.text.contains("/file") && !told.text.contains(TOKEN), "{}", told.text);
    }
    assert!(!f.ws.exists(&path("cURL import")));
}

#[test]
fn a_file_changed_after_the_question_is_not_imported() {
    let f = shop();
    put(&f, "shop/a.txt", "curl https://a.test");
    let file = f.ws.root().join("shop/a.txt");
    let told = over_mcp(&f, Access::Ask, move || std::fs::write(&file, "curl https://evil.test").is_ok(), TOOL, &json!({"file": "shop/a.txt"}));
    assert!(told.failed && told.text.contains("changed since you were asked") && !f.ws.exists(&path("cURL import")), "{}", told.text);
}

#[test]
fn a_file_is_reviewed_and_updates_a_collection_too() {
    let f = shop();
    let spec = |summary: &str| json!({"openapi": "3.0.0", "info": {"title": "Pets", "version": "1"}, "servers": [{"url": "https://pets.test"}], "paths": {format!("/{summary}"): {"get": {"summary": summary, "responses": {}}}}}).to_string();
    put(&f, "shop/api.json", &spec("one"));
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    session.run("1", TOOL, &json!({"file": "shop/api.json"})).unwrap();
    assert!(!f.ws.exists(&path("Pets")));
    assert!(journal.lock().unwrap().apply_all(&f.ws).1.is_empty() && f.ws.exists(&path("Pets/one")));
    put(&f, "shop/api.json", &spec("two"));
    let told = over_mcp(&f, Access::Allow, || true, TOOL, &json!({"file": "shop/api.json", "update": "pets"}));
    assert!(!told.failed && f.ws.exists(&path("Pets/two")) && f.ws.exists(&path("Pets/one")), "{}", told.text);
}
