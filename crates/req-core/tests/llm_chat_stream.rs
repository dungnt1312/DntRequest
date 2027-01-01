//! Streaming chat against a local server sending server-sent events: text and tool calls arrive in
//! pieces, "Stop" is quick, a provider refusing `stream` still works, and no secret value leaves.

mod common;

use common::fake_llm_stream::{Reply, delta, fake_provider, text_answer, tool_answer};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::chat_outbound_redaction::{redact_messages, workspace_secrets};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::llm_chat_agent_loop::{ToolRunner, TurnEnd, TurnEvent, run_chat_turn};
use req_core::llm_chat_protocol::user_message;
use req_core::llm_provider_settings::LlmSettings;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    fn redact(&self, body: &mut Value) -> anyhow::Result<()> {
        redact_messages(body, &workspace_secrets(&self.0.workspace)?);
        Ok(())
    }
}

fn runner(tag: &str) -> Runner {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("req-chat-stream-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let workspace = Workspace::open(dir.join("ws")).unwrap().with_data_dir(dir.join("data"));
    Runner(ToolContext {
        workspace,
        environments: Default::default(),
        confirm_delete: Arc::new(|_| false),
        caller: req_core::caller_policy::Caller::Chat,
        confirm_send: Arc::new(|_| false),
        log: None,
        cancel: None,
        agent: Default::default(),
    })
}

fn settings(base_url: String) -> LlmSettings {
    LlmSettings { base_url, model: "m".into(), api_key: String::new() }
}

const PAUSE: Duration = Duration::from_millis(2);

#[test]
fn text_and_split_tool_calls_are_assembled_from_the_stream() {
    let runner = runner("tools");
    let (url, seen) = fake_provider(vec![
        tool_answer("Saving it. ", &[("a", "save_request", json!({"path": "shop/list", "request": {"url": "{{base_url}}/x"}})), ("b", "read_request", json!({"path": "shop/list"}))], PAUSE),
        text_answer("Done: shop/list is saved.", PAUSE),
    ]);
    let events = Mutex::new(Vec::new());
    let turn = run_chat_turn(&settings(url), &runner, &[user_message("go", &[])], &|e| events.lock().unwrap().push(e), &AtomicBool::new(false)).unwrap();

    assert_eq!(turn.end, TurnEnd::Answered);
    assert_eq!(turn.answer, "Done: shop/list is saved.");
    assert_eq!(runner.0.workspace.read_request(&ItemPath::parse("shop/list").unwrap()).unwrap().url, "{{base_url}}/x");
    let events = events.into_inner().unwrap();
    let text: Vec<&str> = events.iter().filter_map(|e| match e { TurnEvent::Text(t) => Some(t.as_str()), _ => None }).collect();
    assert!(text.len() > 3, "text arrives in pieces: {text:?}");
    assert_eq!(text.concat(), "Saving it. Done: shop/list is saved.");
    assert_eq!(events.iter().filter(|e| matches!(e, TurnEvent::ToolFinished { failed: false, .. })).count(), 2);
    assert!(events.contains(&TurnEvent::Usage { prompt: 900, completion: 40 }));
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0]["stream"], true);
    let messages = seen[1]["messages"].as_array().unwrap();
    assert_eq!(messages[messages.len() - 3]["content"], "Saving it.");
    assert_eq!(messages.last().unwrap()["tool_call_id"], "b");
}

#[test]
fn stop_takes_effect_within_300_ms_while_the_provider_is_silent() {
    let runner = runner("stop");
    let (url, _) = fake_provider(vec![Reply::Hang { events: vec![delta(json!({"content": "Half an "}))] }]);
    let cancel = Arc::new(AtomicBool::new(false));
    let pressed = Arc::new(Mutex::new(None));
    // Stop is pressed a moment after the first text shows, when the provider has gone quiet.
    let on_event = |event| {
        if matches!(event, TurnEvent::Text(_)) {
            let (flag, at) = (cancel.clone(), pressed.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                *at.lock().unwrap() = Some(Instant::now());
                flag.store(true, Ordering::Relaxed);
            });
        }
    };
    let turn = run_chat_turn(&settings(url), &runner, &[user_message("go", &[])], &on_event, &cancel).unwrap();
    assert!(pressed.lock().unwrap().unwrap().elapsed() < Duration::from_millis(300));
    assert_eq!(turn.end, TurnEnd::Stopped);
    assert_eq!(turn.new_messages, vec![json!({"role": "assistant", "content": "Half an "})]);
}

#[test]
fn a_provider_that_refuses_streaming_is_asked_without_it() {
    let runner = runner("fallback");
    let refusal = Reply::Json { status: 400, body: json!({"error": {"message": "stream is not supported"}}) };
    let plain = Reply::Json { status: 200, body: json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "Plain answer"}}]}) };
    let (url, seen) = fake_provider(vec![refusal, plain]);
    let text = Mutex::new(String::new());
    let turn = run_chat_turn(&settings(url), &runner, &[user_message("go", &[])], &|e| if let TurnEvent::Text(t) = e { text.lock().unwrap().push_str(&t) }, &AtomicBool::new(false)).unwrap();
    assert_eq!((turn.answer.as_str(), text.into_inner().unwrap().as_str()), ("Plain answer", "Plain answer"));
    let seen = seen.lock().unwrap();
    assert!(seen[1].get("stream").is_none() && seen[1].get("stream_options").is_none());
}

#[test]
fn an_error_or_a_cut_in_the_middle_of_a_stream_is_reported() {
    let runner = runner("errors");
    let failed = Reply::Stream { events: vec![delta(json!({"content": "so "})), json!({"error": {"message": "overloaded"}})], pause: PAUSE };
    let (url, _) = fake_provider(vec![failed, Reply::Cut { events: vec![delta(json!({"content": "so "}))] }, Reply::Json { status: 500, body: json!({"error": "down"}) }]);
    let run = || run_chat_turn(&settings(url.clone()), &runner, &[user_message("go", &[])], &|_| {}, &AtomicBool::new(false));
    assert!(matches!(run().unwrap().end, TurnEnd::Failed(m) if m.contains("overloaded")));
    assert!(matches!(run().unwrap().end, TurnEnd::Failed(m) if m.contains("closed before")));
    // Nothing happened at all: an error, so the question is not kept.
    assert!(run().unwrap_err().to_string().contains("down"));
}

#[test]
fn no_secret_value_is_sent_to_the_provider() {
    let runner = runner("secret");
    let ws = &runner.0.workspace;
    ws.create_folder(&ItemPath::parse("shop").unwrap()).unwrap();
    // A second secret reads like a message role: it must not corrupt the protocol.
    let variables = vec![EnvVar::new("token", "s3cr3t-value-123"), EnvVar::new("odd", "user")];
    CollectionEnvironments::open(ws, "shop").unwrap().save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    // A request file with the value pasted in, and a user message quoting it.
    let doc = req_core::request_model::RequestDoc { url: "http://x.test/?t=s3cr3t-value-123".into(), ..Default::default() };
    ws.write_request(&ItemPath::parse("shop/leak").unwrap(), &doc).unwrap();
    let (url, seen) = fake_provider(vec![tool_answer("", &[("a", "read_request", json!({"path": "shop/leak"}))], PAUSE), text_answer("ok", PAUSE)]);
    run_chat_turn(&settings(url), &runner, &[user_message("my token is s3cr3t-value-123", &[])], &|_| {}, &AtomicBool::new(false)).unwrap();
    let sent = serde_json::to_string(&*seen.lock().unwrap()).unwrap();
    assert!(!sent.contains("s3cr3t-value-123"), "{sent}");
    assert!(sent.contains("{{token}}"));
    assert_eq!(seen.lock().unwrap()[0]["messages"][1]["role"], "user");
}

/// M1: the model's own list of guesses must come back to it as it wrote it.
#[test]
fn the_models_own_words_do_not_confirm_a_guess() {
    let runner = runner("guess");
    let ws = &runner.0.workspace;
    ws.create_folder(&ItemPath::parse("shop").unwrap()).unwrap();
    let variables = vec![EnvVar::new("pin", "4821"), EnvVar::new("token", "a-long-token-0123456789")];
    CollectionEnvironments::open(ws, "shop").unwrap().save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let text = "4820 4821 4822 a-long-token-0123456789";
    let mut body = json!({"messages": [{"role": "user", "content": text}, {"role": "assistant", "content": text}, {"role": "tool", "tool_call_id": "1", "content": text}]});
    redact_messages(&mut body, &workspace_secrets(ws).unwrap());
    assert_eq!(body["messages"][0]["content"], "4820 {{pin}} 4822 {{token}}");
    assert_eq!(body["messages"][1]["content"], "4820 4821 4822 {{token}}");
    assert_eq!(body["messages"][2]["content"], "4820 {{pin}} 4822 {{token}}");
}
