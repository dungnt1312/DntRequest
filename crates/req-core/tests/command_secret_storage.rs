//! Where the definition of a command secret lives, who may change it, and what everybody else gets to see.

mod command_common;
mod common;

use command_common::{PROGRAM, VALUE, edit_file, fixture_command, request, shop};
use common::{Fixture, contains, path, run, run_error};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::code_snippet::{SnippetLanguage, SnippetRequest};
use req_core::environment_store::{EnvVar, Environment, VariableSource};
use req_core::postman_collection_export::export_postman_v21;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::RequestDoc;
use req_core::send_gateway::QuestionPurpose;
use req_core::trusted_collection_store::TrustedCollection;
use req_core::workspace_store::Workspace;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FILE: &str = "shop/environments/dev.env.json";

fn files_below(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
        if entry.is_dir() { files_below(&entry, found) } else { found.push(entry) }
    }
}

/// `token` as the user's editor sees it.
fn token(f: &Fixture, environment: &str) -> EnvVar {
    f.environments("shop").load(environment).unwrap().variables.into_iter().find(|v| v.key == "token").unwrap()
}

fn is_command(f: &Fixture, environment: &str, name: &str) -> bool {
    let store = f.environments("shop");
    let here = store.load(environment).unwrap().variables.iter().any(|v| v.key == name && v.source == VariableSource::Command);
    here && store.command_of(environment, name).unwrap().is_some()
}

#[test]
fn the_environment_file_holds_only_the_source() {
    let s = shop();
    let file = s.f.file(FILE);
    let rows: serde_json::Value = serde_json::from_str(&file).unwrap();
    assert_eq!(rows["variables"][1], json!({"key": "token", "value": "", "secret": true, "enabled": true, "source": "command"}));
    assert!(rows["variables"][0].get("source").is_none(), "an ordinary variable looks as it always did");
    assert!(!file.contains("command_fixture") && !file.contains(VALUE), "{file}");
    assert_eq!(token(&s.f, "dev").value, "", "nor does the loaded one hold a value");
    s.send(&request());
    assert_eq!((token(&s.f, "dev").value, s.f.file(FILE)), (String::new(), file));
}

/// As with git, a zip or an export: the folder with everything in it, and another computer's vault.
#[test]
fn a_copied_project_has_no_command() {
    let s = shop();
    let elsewhere = s.f.dir.join("elsewhere");
    for file in ["shop/environments/dev.env.json", "shop/collection.json"] {
        let to = elsewhere.join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(s.f.ws.root().join(file), to).unwrap();
    }
    // The same computer, and another one.
    for data in [s.f.data_dir.clone(), s.f.dir.join("other-data")] {
        let mut ctx = s.ctx.clone();
        ctx.workspace = Workspace::open(&elsewhere).unwrap().with_data_dir(&data);
        let store = req_core::collection_environment_store::CollectionEnvironments::open(&ctx.workspace, "shop").unwrap();
        assert!(store.command_of("dev", "token").unwrap().is_none() && store.commands_set("dev").unwrap().is_empty());
        assert_eq!(store.load("dev").unwrap().variables[1].source, VariableSource::Command, "it still says what is missing");
        TrustedCollection::open(&ctx.workspace, "shop").unwrap().set_allowed_hosts(vec![format!("127.0.0.1:{}", s.port)]).unwrap();
        let outcome = req_core::send_gateway::send_saved(&ctx, &path("shop/orders"), &request(), Some("dev"), Caller::User);
        assert_eq!(outcome.record().error.as_deref(), Some("Couldn't get \"token\": it is not set on this computer"));
    }
    assert_eq!(s.runs("dev"), 0);
}

/// A pulled file turns no value of the user into a command.
#[test]
fn a_file_cannot_take_a_secret_away() {
    let s = shop();
    s.f.environments("shop").set_variable("dev", "key", "value-of-the-user", None).unwrap();
    edit_file(&s.f, "dev", "key", |row| row["source"] = "command".into());
    let key = s.f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == "key").unwrap();
    assert_eq!((key.source, key.value.as_str()), (VariableSource::Value, "value-of-the-user"));
}

#[test]
fn rename_and_delete_follow() {
    let s = shop();
    let store = s.f.environments("shop");
    s.send(&request());
    // The row in the variables table gets another name, letter by letter.
    for name in ["toke", "key"] {
        let base = store.load("dev").unwrap().variables;
        let mut edited = base.clone();
        edited[1].key = name.into();
        store.save_edits("dev", &base, edited).unwrap();
        assert!(is_command(&s.f, "dev", name) && store.commands_set("dev").unwrap().len() == 1);
    }
    let named = |name: &str| RequestDoc { url: "{{base}}/x?k={{NAME}}".replace("NAME", name), ..Default::default() };
    s.send(&named("key"));
    assert_eq!(s.runs("dev"), 2, "a value belongs to the name it was fetched for");
    // Without a name it would be lost.
    let base = store.load("dev").unwrap().variables;
    let mut edited = base.clone();
    edited[1].key.clear();
    assert!(store.save_edits("dev", &base, edited).unwrap_err().to_string().contains("needs a name"));

    store.rename("dev", "test").unwrap();
    assert!(is_command(&s.f, "test", "key"));
    s.send_as(&named("key"), "test", Caller::User);
    assert_eq!(s.runs("dev"), 3);
    // Deleted with its row, and with its environment.
    let base = store.load("test").unwrap().variables;
    store.save_edits("test", &base, base[..1].to_vec()).unwrap();
    assert!(store.commands_set("test").unwrap().is_empty());
    store.save_command("test", "key", fixture_command(&["print", "tok-1234"])).unwrap();
    store.delete("test").unwrap();
    store.save(&Environment { name: "test".into(), ..Default::default() }).unwrap();
    assert!(store.commands_set("test").unwrap().is_empty() && store.load("test").unwrap().variables.is_empty());
}

#[test]
fn the_table_changes_no_command() {
    let s = shop();
    let store = s.f.environments("shop");
    let base = store.load("dev").unwrap().variables;
    // Another row, a switched off one, and one that says it is a command without being one.
    let mut edited = base.clone();
    edited[0].value = "http://other.test".into();
    edited[1].enabled = false;
    edited[1].source = VariableSource::Value;
    edited.push(EnvVar { source: VariableSource::Command, ..EnvVar::new("made-up", "") });
    store.save_edits("dev", &base, edited).unwrap();
    assert!(is_command(&s.f, "dev", "token") && !token(&s.f, "dev").enabled);
    let made_up = store.load("dev").unwrap().variables.into_iter().find(|v| v.key == "made-up").unwrap();
    assert_eq!(made_up.source, VariableSource::Value);
    let base = store.load("dev").unwrap().variables;
    let mut edited = base.clone();
    edited[1].value = "typed-over".into();
    assert!(store.save_edits("dev", &base, edited).unwrap_err().to_string().contains("gets its value from a command"));
}

#[test]
fn a_value_becomes_a_command_and_back() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 1);
    let store = f.environments("shop");
    store.save_command("dev", "token", fixture_command(&["print", "tok-1234"])).unwrap();
    assert!(is_command(&f, "dev", "token"));
    let hidden = req_core::chat_composer_projects::secrets_of_projects(std::slice::from_ref(&f.ws)).unwrap();
    assert_eq!(hidden.mask(common::TOKEN), "{{token}}", "the value it had stays hidden");
    store.save(&Environment { name: "copy".into(), variables: store.load("dev").unwrap().variables, ..Default::default() }).unwrap();
    assert!(!is_command(&f, "copy", "token"));
    store.copy_commands("dev", "copy").unwrap();
    assert!(is_command(&f, "copy", "token"));
    store.delete_command("dev", "token").unwrap();
    let back = token(&f, "dev");
    assert!(back.source == VariableSource::Value && back.secret && back.value.is_empty() && !is_command(&f, "dev", "token"));
    for name in ["", "oauth_access_token", "$uuid", "a}b"] {
        assert!(store.save_command("dev", name, fixture_command(&["print", "tok-1234"])).is_err(), "{name:?}");
    }
}

#[test]
fn a_test_tells_the_length_only() {
    let s = shop();
    let store = s.f.environments("shop");
    let cancel = Default::default();
    let tested = store.test_command("dev", "token", fixture_command(&["print", "tok-of-the-test"]), &cancel).unwrap();
    assert_eq!((tested.characters, Path::new(&tested.program)), (15, Path::new(PROGRAM)));
    let hidden = req_core::chat_composer_projects::secrets_of_projects(std::slice::from_ref(&s.f.ws)).unwrap();
    assert_eq!(hidden.mask("tok-of-the-test"), "{{token}}");
    s.f.environments("shop").set_variable("dev", "other", "known-secret-1", None).unwrap();
    let failed = store.test_command("dev", "token", fixture_command(&["fail", "7", "bad key known-secret-1"]), &cancel).err().unwrap();
    assert_eq!(failed.to_string(), "Couldn't get \"token\": the command failed (exit code 7)\nbad key {{other}}");
    s.send(&request());
    assert_eq!(s.runs("dev"), 1, "a test leaves nothing for sends");
}

fn agent(s: &command_common::Shop, caller: Caller) -> ToolContext {
    ToolContext { log: Some(s.log.clone()), confirm_send: Arc::new(|_| true), ..s.f.context(caller) }
}

#[test]
fn agents_cannot_see_or_change_a_command() {
    let s = shop();
    s.f.ws.write_request(&path("shop/orders"), &request()).unwrap();
    for caller in [Caller::Mcp, Caller::Chat] {
        let ctx = agent(&s, caller);
        let seen = run(&ctx, "read_environment", json!({"collection": "shop", "environment": "dev"}));
        assert_eq!(seen["variables"][1], json!({"key": "token", "secret": true, "enabled": true, "source": "command", "set_on_this_computer": true}));
        let refused = run_error(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "token", "value": "tok-of-the-agent"}));
        assert!(refused.contains("only the user can change that"), "{refused}");
        // Whatever a tool is given, no answer has the program or the value, and the definition stays.
        for name in default_registry().names() {
            let args = json!({"path": "shop/orders", "collection": "shop", "environment": "dev", "name": "dev", "key": "token", "value": "tok-of-the-agent", "source": "value", "command": {"program": "calc"}, "program": "calc", "arguments": ["x"], "query": "token", "folder": "shop", "id": 1});
            let answer = default_registry().run(&ctx, name, &args).map_or_else(|error| format!("{error:#}"), |value| value.to_string());
            assert!(!answer.contains("command_fixture") && !answer.contains(VALUE), "{name}: {answer}");
            if !s.f.ws.root().join(FILE).is_file() || s.f.environments("shop").find("dev").unwrap().is_none() {
                panic!("{name} removed the environment");
            }
        }
        assert_eq!(s.f.environments("shop").command_of("dev", "token").unwrap().unwrap().program, PROGRAM);
    }
    s.unset();
    let seen = run(&agent(&s, Caller::Mcp), "read_environment", json!({"collection": "shop", "environment": "dev"}));
    assert_eq!((&seen["variables"][1]["source"], &seen["variables"][1]["set_on_this_computer"]), (&json!("command"), &json!(false)));
}

#[test]
fn a_capture_cannot_write_into_a_command() {
    let s = shop();
    let capture: Capture = serde_json::from_value(json!({"into": "token", "scope": "environment", "source": "body"})).unwrap();
    assert_eq!(capture.scope, CaptureScope::Environment);
    let doc = RequestDoc { captures: vec![capture], ..request() };
    for caller in [Caller::User, Caller::Mcp] {
        let outcome = s.send_as(&doc, "dev", caller);
        let error = outcome.record().captures[0].error.clone().unwrap_or_default();
        assert!(error.contains("gets its value from a command"), "{:?}", outcome.record().captures);
    }
    assert!(is_command(&s.f, "dev", "token"));
    assert!(s.asked.lock().unwrap().iter().all(|question| question.purpose == QuestionPurpose::Send), "nobody is asked about replacing it");
}

#[test]
fn no_trace_of_the_value_in_any_file() {
    let s = shop();
    s.f.ws.write_request(&path("shop/orders"), &request()).unwrap();
    s.send(&request());
    s.refuse(1);
    s.send(&request());
    let answer = run(&agent(&s, Caller::Mcp), "send_request", json!({"path": "shop/orders", "environment": "dev"})).to_string();
    assert!(answer.contains("{{token}}") && !answer.contains(VALUE), "{answer}");
    let req_core::send_gateway::SendOutcome::Sent { response, .. } = s.send(&request()) else { panic!("not sent") };
    req_core::response_examples_store::save_example(&s.f.ws, &path("shop/orders"), "with the value", &request(), &response).unwrap();
    s.log.flush();
    let mut files = Vec::new();
    files_below(&s.f.dir, &mut files);
    assert!(files.iter().any(|file| file.ends_with("log.sqlite")) && files.iter().any(|file| file.extension().is_some_and(|e| e == "vault")), "{files:?}");
    let wide: String = VALUE.chars().flat_map(|c| [c, '\0']).collect();
    for file in &files {
        let bytes = std::fs::read(file).unwrap();
        assert!(!contains(&bytes, VALUE) && !contains(&bytes, &wide), "{}", file.display());
    }
}

#[test]
fn exports_and_snippets_say_where_it_comes_from() {
    let s = shop();
    s.f.ws.write_request(&path("shop/orders"), &request()).unwrap();
    s.send(&request());
    let export = export_postman_v21(&s.f.ws, "shop", Some("dev")).unwrap();
    assert!(export.notes.iter().any(|note| note.starts_with("token: its value comes from a command")), "{:?}", export.notes);
    let snippet = SnippetRequest::new(&s.ctx, Some("shop"), Some(&path("shop/orders")), Some("dev"), &request()).unwrap().code(SnippetLanguage::Python).unwrap();
    assert!(snippet.contains("{{token}} (from a command)"), "{snippet}");
    assert!(!snippet.contains(VALUE) && !export.json.to_string().contains(VALUE));
}

/// A definition says which program runs with the rights of the user: only the collection settings change, test or
/// read one, and only the cache and "Test" start it.
#[test]
fn only_the_ui_changes_definitions() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    ["req-core/src", "req-app/src", "req-cli/src"].iter().map(|dir| crates.join(dir)).filter(|dir| dir.is_dir()).for_each(|dir| files_below(&dir, &mut files));
    let that_call = |call: &str| -> Vec<String> {
        let calling = files.iter().filter(|file| !file.to_string_lossy().ends_with("_tests.rs") && std::fs::read_to_string(file).is_ok_and(|text| text.contains(call)));
        let mut names: Vec<String> = calling.map(|file| file.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    };
    for call in [".save_command(", ".delete_command(", ".test_command(", ".forget_command(", ".command_of("] {
        assert_eq!(that_call(call), ["command_editor.rs"], "{call}");
    }
    assert_eq!(that_call(".copy_commands("), ["environment_actions.rs"]);
    assert_eq!(that_call("run_command("), ["command_secret_cache.rs", "command_secret_runner.rs", "command_secret_store.rs"]);
    assert_eq!(that_call(".commands.insert("), ["command_secret_store.rs"]);
}