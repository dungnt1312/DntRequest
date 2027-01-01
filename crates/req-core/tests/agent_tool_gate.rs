//! What every tool call of an agent passes, whatever the tool: over the real MCP server, and in
//! the chat's write session.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_server::{McpServerHandle, McpServerOptions, start_mcp_server};
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_model::{RequestBody, RequestDoc};
use req_core::secret_guess_guard::{GUESS_LOCKED, GUESS_REFUSED, GuessAlert, HitKind, MAX_HITS, is_locked, take_alerts, unlock_agents};
use req_core::send_gateway::{QuestionPurpose, SendQuestion};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Asked = Arc<Mutex<Vec<SendQuestion>>>;

/// The server with writes allowed; send questions are recorded and answered with `yes`.
fn server(f: &Fixture, yes: bool) -> (McpServerHandle, Asked) {
    let asked = Asked::default();
    let seen = asked.clone();
    let mut ctx = f.context(Caller::Mcp);
    ctx.confirm_send = Arc::new(move |q| {
        seen.lock().unwrap().push(q.clone());
        yes
    });
    let permissions = McpPermissions { write: Access::Allow, ..Default::default() };
    let options = McpServerOptions { permissions, ..McpServerOptions::new(0, "t") };
    (start_mcp_server(options, Arc::new(move |_: Option<&str>| Ok(ctx.clone()))).unwrap(), asked)
}

/// The tool's text and whether it is an error.
fn call(server: &McpServerHandle, name: &str, arguments: Value) -> (String, bool) {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://127.0.0.1:{}/mcp", server.port());
    let reply: Value = serde_json::from_str(&client.post(url).header("Authorization", "Bearer t").body(body.to_string()).send().unwrap().text().unwrap()).unwrap();
    (reply["result"]["content"][0]["text"].as_str().unwrap().to_string(), reply["result"]["isError"].as_bool().unwrap())
}

fn with_pin(f: &Fixture) {
    f.environments("shop").save(&Environment { name: "qa".into(), variables: vec![EnvVar::new("pin", "4821")], ..Default::default() }).unwrap();
}

/// M6: the user pasted the value into a request; the tool that reads it knows nothing of masking.
#[test]
fn results_and_errors_of_every_tool_are_masked_over_mcp() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let body = RequestBody::Raw { content_type: "text/plain".into(), text: format!("key={TOKEN}") };
    f.ws.write_request(&path("shop/r"), &RequestDoc { url: "http://a.test".into(), body, docs: TOKEN.into(), ..Default::default() }).unwrap();
    std::fs::write(f.ws.root().join(format!("shop/{TOKEN}.req.json")), "{}").unwrap();
    let (server, _) = server(&f, true);
    let (text, failed) = call(&server, "read_request", json!({"path": "shop/r"}));
    assert!(!failed && text.contains("key={{token}}") && !text.contains(TOKEN), "{text}");
    let (text, _) = call(&server, "save_request", json!({"path": "shop/r", "request": {"method": "PUT"}}));
    assert!(text.contains("\"PUT\"") && !text.contains(TOKEN), "{text}");
    let (text, _) = call(&server, "list_items", json!({}));
    assert!(!text.contains(TOKEN), "{text}");
}

#[test]
fn a_damaged_store_answers_nothing_over_mcp() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    f.ws.write_request(&path("shop/r"), &RequestDoc { docs: TOKEN.into(), ..Default::default() }).unwrap();
    let vault = f.data_dir.join("vault").join(format!("{}.vault", f.trusted("shop").id()));
    std::fs::write(vault, b"garbage").unwrap();
    let (server, _) = server(&f, true);
    let (text, failed) = call(&server, "read_request", json!({"path": "shop/r"}));
    assert!(failed && !text.contains(TOKEN), "{text}");
}

/// M1: many guesses in one call; the answer must not say which one was right.
#[test]
fn guesses_in_arguments_are_refused_alike_and_lock_the_tools() {
    let f = Fixture::new();
    with_pin(&f);
    let (server, _) = server(&f, true);
    let guesses: String = (4800..4900).map(|n| format!("{n} ")).collect();
    let escaped: String = guesses.chars().map(|c| format!("\\x{:02x}", c as u32)).collect();
    let mut answers = Vec::new();
    for (tool, args) in [
        ("save_request", json!({"path": "shop/g", "request": {"docs": guesses}})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "qa", "key": "x", "value": guesses, "secret": false})),
        ("send_request", json!({"collection": "shop", "request": {"url": "http://127.0.0.1:9/", "body": {"type": "raw", "text": guesses}}})),
        ("import_curl", json!({"path": "shop/g", "curl": format!("curl http://a.test -d $'{escaped}'")})),
    ] {
        let (text, failed) = call(&server, tool, args);
        assert!(failed, "{tool}: {text}");
        answers.push(text);
    }
    // Alike but for the argument and the countdown, which depends on how many there were only.
    let places = ["/request/docs", "/value", "/request/body/text", "/curl"];
    let texts: Vec<String> = (1..MAX_HITS).rev().zip(places).map(|(left, place)| format!("{GUESS_REFUSED} It is in the argument {place}. {left} more such call{} the tools.", if left == 1 { " locks" } else { "s lock" })).collect();
    assert_eq!(answers, texts);
    assert!(!answers[0].contains("pin") && !answers[0].contains("4821"));
    assert!(!f.ws.exists(&path("shop/g")));
    assert!(!is_locked(&f.ws, Caller::Mcp));
    for _ in 4..MAX_HITS {
        call(&server, "create_folder", json!({"path": "shop/4821"}));
    }
    assert!(is_locked(&f.ws, Caller::Mcp) && !is_locked(&f.ws, Caller::Chat));
    assert!(call(&server, "create_folder", json!({"path": "shop/new"})).0.starts_with(GUESS_LOCKED));
    unlock_agents(f.ws.root());
    assert!(!call(&server, "create_folder", json!({"path": "shop/new"})).1);
}

/// Reading goes on while the tools are locked, but not as a way to guess on: one hit there locks reading as well.
#[test]
fn a_locked_agent_reads_on_until_a_read_holds_a_secret() {
    let f = Fixture::new();
    with_pin(&f);
    f.ws.write_request(&path("shop/r"), &RequestDoc { docs: "the pin is 4821".into(), ..Default::default() }).unwrap();
    let mut permissions = McpPermissions { write: Access::Allow, delete: Access::Allow, ..Default::default() };
    permissions.send = Access::Allow;
    let ctx = f.context(Caller::Mcp);
    let server = start_mcp_server(McpServerOptions { permissions, ..McpServerOptions::new(0, "t") }, Arc::new(move |_: Option<&str>| Ok(ctx.clone()))).unwrap();
    (0..MAX_HITS).for_each(|_| drop(call(&server, "create_folder", json!({"path": "shop/4821"}))));
    for (tool, args) in [
        ("create_folder", json!({"path": "shop/new"})),
        ("send_request", json!({"request": {"url": "http://127.0.0.1:1/"}})),
        ("run_collection", json!({"path": "shop"})),
        ("delete_item", json!({"path": "shop/r"})),
        ("clear_cookies", json!({"collection": "shop"})),
    ] {
        let (text, failed) = call(&server, tool, args);
        assert!(failed && text.starts_with(GUESS_LOCKED) && text.contains("only read still work"), "{tool}: {text}");
    }
    let (text, failed) = call(&server, "read_request", json!({"path": "shop/r"}));
    assert!(!failed && text.contains("the pin is {{pin}}"), "{text}");
    assert!(!call(&server, "list_environments", json!({"collection": "shop"})).1);

    let (text, failed) = call(&server, "read_request", json!({"path": "shop/4821"}));
    assert!(failed && text.starts_with(&format!("{GUESS_REFUSED} It is in the argument /path. ")) && !text.contains("pin"), "{text}");
    let (text, failed) = call(&server, "list_items", json!({}));
    assert!(failed && text.starts_with(GUESS_LOCKED) && !text.contains("only read still work"), "{text}");
    unlock_agents(f.ws.root());
    assert!(!call(&server, "list_items", json!({})).1);
}

/// The message with "Unlock" may be closed or pushed out by others.
#[test]
fn a_locked_agent_that_goes_on_brings_the_unlock_message_back() {
    let f = Fixture::new();
    with_pin(&f);
    let (server, _) = server(&f, true);
    // Other tests of this program cause alerts of their own.
    let ours = || take_alerts().into_iter().filter(|alert| alert.root == f.ws.root()).collect::<Vec<_>>();
    let lock = || (0..MAX_HITS).for_each(|_| drop(call(&server, "create_folder", json!({"path": "shop/4821"}))));
    let locked = GuessAlert { root: f.ws.root().to_path_buf(), caller: Caller::Mcp, name: "pin".into(), collection: Some("shop".into()), kind: HitKind::Refused, locked: true };
    let write = || call(&server, "create_folder", json!({"path": "shop/new"}));
    lock();
    assert_eq!(ours().last(), Some(&locked));
    assert!(write().0.starts_with(GUESS_LOCKED));
    assert_eq!(ours(), [locked.clone()]);
    write();
    assert_eq!(ours(), [], "not at every call");

    // A message still waiting when the user unlocks would tell of a lock that is gone.
    unlock_agents(f.ws.root());
    lock();
    write();
    assert_eq!(unlock_agents(f.ws.root()), [Caller::Mcp]);
    assert!(ours().iter().all(|alert| !alert.locked));
    assert_eq!(unlock_agents(f.ws.root()), []);
}
#[test]
fn the_chat_session_has_the_same_gate_with_and_without_review() {
    let f = Fixture::new();
    with_pin(&f);
    f.ws.write_request(&path("shop/r"), &RequestDoc { docs: "the pin is 4821".into(), ..Default::default() }).unwrap();
    for review in [true, false] {
        let session = ChatWriteSession::new(f.context(Caller::Chat), review, SharedJournal::default(), 1);
        let error = session.run("1", "save_request", &json!({"path": "shop/g", "request": {"docs": "4820 4821"}})).unwrap_err().to_string();
        assert!(error.starts_with("Refused:") && !f.ws.exists(&path("shop/g")), "{error}");
        let read = session.run("2", "read_request", &json!({"path": "shop/r"})).unwrap();
        assert_eq!(read["request"]["docs"], "the pin is {{pin}}");
    }
}

/// M7: swapping a secret would send the user's next requests to somebody else's account.
#[test]
fn replacing_a_secret_asks_the_user_by_name() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let set = |value: &str| json!({"collection": "shop", "environment": "dev", "key": "token", "value": value});
    let (no, asked) = server(&f, false);
    let (text, failed) = call(&no, "set_environment_variable", set("attacker-account"));
    assert!(failed && text.contains("did not confirm"), "{text}");
    assert_eq!(f.environments("shop").load("dev").unwrap().vars()["token"], TOKEN);
    let question = asked.lock().unwrap()[0].clone();
    assert_eq!(question.purpose, QuestionPurpose::ReplaceSecret { name: "token".into() });
    assert_eq!((question.collection.as_deref(), question.environment.as_deref()), (Some("shop"), Some("dev")));
    assert!(!format!("{question:?}").contains("attacker-account"));
    // A new variable is no replacement.
    assert!(!call(&no, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "fresh", "value": "fresh-value"})).1);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // Deleting the file first does not turn the secret into a new one.
    std::fs::remove_file(f.ws.root().join("shop/environments/dev.env.json")).unwrap();
    assert!(call(&no, "set_environment_variable", set("attacker-account")).1);

    let (yes, _) = server(&f, true);
    assert!(!call(&yes, "set_environment_variable", set("rotated-value-1")).1);
    assert_eq!(f.environments("shop").load("dev").unwrap().vars()["token"], "rotated-value-1");
}

#[test]
fn an_agent_cannot_switch_a_variable_back_on() {
    let f = Fixture::new();
    let off = |key: &str, secret| EnvVar { secret, enabled: false, ..EnvVar::new(key, "old-value-1") };
    f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![off("token", true), off("base", false)], ..Default::default() }).unwrap();
    let (server, _) = server(&f, true);
    for key in ["token", "base"] {
        let (text, failed) = call(&server, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": key, "value": format!("new-value-of-{key}")}));
        assert!(!failed && text.contains("\"enabled\": false"), "{text}");
    }
    let env = f.environments("shop").load("dev").unwrap();
    assert!(env.variables.iter().all(|v| !v.enabled && v.value == format!("new-value-of-{}", v.key)));
}

/// M5: a value too short to find in a text is not accepted as a secret.
#[test]
fn values_too_short_to_protect_are_not_accepted_as_secrets() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let (server, _) = server(&f, true);
    let set = |secret: Value| json!({"collection": "shop", "environment": "dev", "key": "pin", "value": "12", "secret": secret});
    for secret in [Value::Null, json!(true)] {
        let (text, failed) = call(&server, "set_environment_variable", set(secret));
        assert!(failed && text.contains("minimum 4 characters"), "{text}");
    }
    assert!(!call(&server, "set_environment_variable", set(json!(false))).1);

    let store = f.environments("shop");
    let base = store.load("dev").unwrap().variables;
    let mut edited = base.clone();
    edited.push(EnvVar::new("code", "77"));
    let error = store.save_edits("dev", &base, edited).unwrap_err().to_string();
    assert!(error.contains("\"code\"") && error.contains("minimum 4 characters") && !error.contains("77"), "{error}");
    // Not yet filled in is fine, and so is an old one nobody touched.
    let mut edited = base.clone();
    edited.push(EnvVar::new("later", ""));
    store.save_edits("dev", &base, edited).unwrap();
    store.save(&Environment { name: "old".into(), variables: vec![EnvVar::new("pin", "12")], ..Default::default() }).unwrap();
    let base = store.load("old").unwrap().variables;
    let mut edited = base.clone();
    edited.push(EnvVar::new("other", "long-enough"));
    store.save_edits("old", &base, edited).unwrap();
}

/// L4: a head that arrives one byte at a time does not hold its slot past the deadline.
#[test]
fn a_dribbling_head_is_cut_off() {
    let f = Fixture::new();
    let (server, _) = server(&f, true);
    let started = Instant::now();
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", server.port())).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    let mut closed = false;
    while !closed && started.elapsed() < Duration::from_secs(12) {
        let sent = socket.write_all(b"P");
        let mut answer = [0u8; 64];
        closed = sent.is_err() || !matches!(&socket.read(&mut answer), Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut));
    }
    assert!(closed && started.elapsed() < Duration::from_secs(9), "{:?}", started.elapsed());
    assert!(!call(&server, "list_items", json!({})).1);
}
