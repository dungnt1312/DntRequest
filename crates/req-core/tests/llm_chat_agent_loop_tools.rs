//! One chat turn end to end against a local OpenAI-compatible server: the model asks for
//! `save_request`, the loop runs it through the real tool registry, feeds the result back and
//! returns the final answer. Also: a refused delete reaches the model as "not deleted".

use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::item_path::ItemPath;
use req_core::llm_chat_agent_loop::{MAX_TOOL_ROUNDS, ToolRunner, TurnEnd, TurnEvent, run_chat_turn};
use req_core::llm_chat_protocol::user_message;
use req_core::llm_provider_settings::LlmSettings;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct Runner(ToolContext);

impl ToolRunner for Runner {
    fn definitions(&self) -> Value {
        default_registry().definitions()
    }
    fn step_label(&self, name: &str, args: &Value) -> String {
        default_registry().label(name, args)
    }
    fn run(&self, name: &str, args: &Value) -> anyhow::Result<Value> {
        default_registry().run(&self.0, name, args)
    }
    fn system_prompt(&self) -> String {
        "test".into()
    }
    fn redact(&self, _body: &mut Value) -> anyhow::Result<()> {
        Ok(())
    }
}

fn temp_workspace(tag: &str) -> Workspace {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("req-chat-loop-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    Workspace::open(dir).unwrap()
}

/// Answers each POST with the next scripted reply and records the request bodies.
fn fake_llm(replies: Vec<Value>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/v1", server.server_addr().to_ip().unwrap().port());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for reply in replies {
            let Ok(mut request) = server.recv() else { return };
            let mut body = String::new();
            request.as_reader().read_to_string(&mut body).unwrap();
            log.lock().unwrap().push(serde_json::from_str(&body).unwrap());
            let header = tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap();
            request.respond(tiny_http::Response::from_string(reply.to_string()).with_header(header)).unwrap();
        }
    });
    (url, seen)
}

fn tool_call(name: &str, args: Value) -> Value {
    json!({"choices": [{"finish_reason": "tool_calls", "message": {"role": "assistant", "content": null,
        "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": name, "arguments": args.to_string()}}]}}]})
}

fn text(answer: &str) -> Value {
    json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": answer}}]})
}

#[test]
fn a_turn_runs_the_tool_the_model_asked_for_and_returns_its_answer() {
    let ws = temp_workspace("save");
    let (base_url, seen) = fake_llm(vec![
        tool_call("save_request", json!({"path": "shop/users/list", "request": {"method": "GET", "url": "{{base_url}}/users"}})),
        text("Created shop/users/list."),
    ]);
    let settings = LlmSettings { base_url, model: "m".into(), api_key: String::new() };
    let runner = Runner(ToolContext { workspace: ws.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: req_core::caller_policy::Caller::Chat, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() });
    let steps = Mutex::new(Vec::new());
    let turn = run_chat_turn(&settings, &runner, &[user_message("create a list users request", &[])], &|e| if let TurnEvent::ToolStarted { label, .. } = e { steps.lock().unwrap().push(label) }, &AtomicBool::new(false)).unwrap();

    assert_eq!(turn.answer, "Created shop/users/list.");
    let saved = ws.read_request(&ItemPath::parse("shop/users/list").unwrap()).unwrap();
    assert_eq!((saved.method.as_str(), saved.url.as_str()), ("GET", "{{base_url}}/users"));
    assert_eq!(steps.lock().unwrap().len(), 1);
    // The second request carries the tool result back to the model, and the tools were offered.
    let seen = seen.lock().unwrap();
    assert!(seen[0]["tools"].as_array().is_some_and(|t| t.len() >= 11));
    let last = seen[1]["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["role"], "tool");
    assert!(last["content"].as_str().unwrap().contains("\"saved\""));
}

#[test]
fn a_refused_delete_keeps_the_file_and_tells_the_model() {
    let ws = temp_workspace("delete");
    let path = ItemPath::parse("shop/ping").unwrap();
    ws.write_request(&path, &Default::default()).unwrap();
    let (base_url, seen) = fake_llm(vec![tool_call("delete_item", json!({"path": "shop/ping"})), text("You refused, so I did not delete it.")]);
    let settings = LlmSettings { base_url, model: "m".into(), api_key: String::new() };
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let runner = Runner(ToolContext {
        workspace: ws.clone(),
        environments: Default::default(),
        confirm_delete: Arc::new(move |question| {
            log.lock().unwrap().push(question.action.clone());
            false
        }),
        caller: req_core::caller_policy::Caller::Chat,
        confirm_send: Arc::new(|_| false),
        log: None,
        cancel: None,
        agent: Default::default(),
    });
    run_chat_turn(&settings, &runner, &[user_message("delete ping", &[])], &|_| {}, &AtomicBool::new(false)).unwrap();

    assert!(ws.exists(&path));
    assert_eq!(*asked.lock().unwrap(), vec!["Delete shop/ping".to_string()]);
    let seen = seen.lock().unwrap();
    assert!(seen[1]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().contains("\"deleted\":false"));
}

fn chat(ws: &Workspace) -> Runner {
    Runner(ToolContext { workspace: ws.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: req_core::caller_policy::Caller::Chat, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() })
}

/// The user reads in the answer itself that the limit ended it, and how to go on, whatever the model says or does not say.
#[test]
fn a_turn_that_reaches_the_limit_says_so() {
    assert_eq!(MAX_TOOL_ROUNDS, 30);
    for last in ["Half of it is done.", ""] {
        let ws = temp_workspace("limit");
        let mut replies: Vec<Value> = (0..MAX_TOOL_ROUNDS).map(|_| tool_call("list_items", json!({}))).collect();
        replies.push(text(last));
        let (base_url, seen) = fake_llm(replies);
        let settings = LlmSettings { base_url, model: "m".into(), api_key: String::new() };
        let shown = Mutex::new(String::new());
        let turn = run_chat_turn(&settings, &chat(&ws), &[user_message("do a lot", &[])], &|e| if let TurnEvent::Text(piece) = e { shown.lock().unwrap().push_str(&piece) }, &AtomicBool::new(false)).unwrap();
        assert_eq!(turn.end, TurnEnd::Answered);
        for text in [&turn.answer, &*shown.lock().unwrap()] {
            assert!(text.starts_with(last) && text.contains("30 rounds of tool calls") && text.contains("\"continue\""), "{text}");
        }
        assert_eq!(seen.lock().unwrap().len(), MAX_TOOL_ROUNDS + 1);
        assert_eq!(seen.lock().unwrap()[MAX_TOOL_ROUNDS]["tool_choice"], "none");
        // "continue" is a normal question after it: the history ends with an answer that is not empty.
        let last_message = turn.new_messages.last().unwrap();
        assert!(last_message["role"] == "assistant" && last_message["content"].as_str().is_some_and(|text| !text.is_empty()), "{last_message}");
    }
}

#[test]
fn a_turn_below_the_limit_says_nothing_about_it() {
    let ws = temp_workspace("below");
    let mut replies: Vec<Value> = (1..MAX_TOOL_ROUNDS).map(|_| tool_call("list_items", json!({}))).collect();
    replies.push(text("Done."));
    let (base_url, _) = fake_llm(replies);
    let settings = LlmSettings { base_url, model: "m".into(), api_key: String::new() };
    let turn = run_chat_turn(&settings, &chat(&ws), &[user_message("do a lot", &[])], &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(turn.answer, "Done.");
}