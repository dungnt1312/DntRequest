//! One AI chat turn: send the conversation + tool schemas, run every tool call the model asks for,
//! feed the results back, repeat until it answers in text (at most `MAX_TOOL_ROUNDS` rounds, then
//! one last request with `tool_choice: "none"`, whose answer says that the limit ended it). Progress is reported as `TurnEvent`s. Blocking —
//! run on a background thread.

pub use crate::llm_chat_transport::CANCELLED;
use crate::llm_chat_protocol::{assistant_reply, message_text, request_body};
use crate::llm_chat_transport::post_chat_cancellable;
use crate::llm_provider_settings::LlmSettings;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

pub const MAX_TOOL_ROUNDS: usize = 30;

/// What the loop needs from the app: the tools the model may call and the system prompt. The app
/// implements it over the built-in tool registry plus the connected MCP servers.
pub trait ToolRunner {
    /// OpenAI `tools` array.
    fn definitions(&self) -> Value;
    /// Short progress text shown while the tool runs.
    fn step_label(&self, name: &str, args: &Value) -> String;
    fn run(&self, name: &str, args: &Value) -> Result<Value>;
    /// Like `run`, for runners that keep track of which call changed what.
    fn run_call(&self, _call_id: &str, name: &str, args: &Value) -> Result<Value> {
        self.run(name, args)
    }
    fn system_prompt(&self) -> String;
    /// Last gate before a request leaves for the provider: removes secret values from the body.
    /// An error stops the turn (nothing is sent).
    fn redact(&self, body: &mut Value) -> Result<()>;
}
const CUT_OFF_NOTE: &str = "\n\n_(The answer was cut off by the provider's limit.)_";

/// For the user, behind whatever the model says in the last round.
fn limit_note() -> String {
    format!("\n\n_(Stopped after {MAX_TOOL_ROUNDS} rounds of tool calls, the limit of one answer. Type \"continue\" to go on.)_")
}

#[derive(Debug, Clone, PartialEq)]
pub enum TurnEvent {
    /// The next piece of the answer text.
    Text(String),
    ToolStarted { id: String, name: String, label: String, args: Value },
    ToolFinished { id: String, result: Value, failed: bool },
    /// Token counts of one request, when the provider reports them.
    Usage { prompt: u64, completion: u64 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TurnEnd {
    Answered,
    Stopped,
    Failed(String),
}

/// What a finished turn adds to the conversation.
#[derive(Debug, Clone)]
pub struct ChatTurn {
    /// Assistant + tool messages to append after the user's message (wire format, for later turns).
    pub new_messages: Vec<Value>,
    /// Final answer text (markdown); empty when the turn did not end with an answer.
    pub answer: String,
    pub end: TurnEnd,
}

/// `history` ends with the new user message. Setting `cancel` stops the turn within a moment.
///
/// An error means nothing happened (no text, no tool ran), so the question can be dropped. A turn
/// that fails or is stopped later returns `Ok` with `end` saying why, and messages that are valid
/// to send again.
pub fn run_chat_turn(settings: &LlmSettings, tools: &dyn ToolRunner, history: &[Value], on_event: &dyn Fn(TurnEvent), cancel: &AtomicBool) -> Result<ChatTurn> {
    let stopped = || cancel.load(Ordering::Relaxed);
    let system = tools.system_prompt();
    let definitions = tools.definitions();
    let mut conversation = history.to_vec();
    let start = conversation.len();
    for round in 0..=MAX_TOOL_ROUNDS {
        let last_round = round == MAX_TOOL_ROUNDS;
        let mut partial = String::new();
        let reply = (|| {
            anyhow::ensure!(!stopped(), CANCELLED);
            // Masked before `request_body` cuts old tool results (a cut secret would no longer
            // match), and again for what it adds.
            let mut safe = json!({"messages": conversation});
            tools.redact(&mut safe)?;
            let history = safe["messages"].as_array().cloned().unwrap_or_default();
            let mut body = request_body(&settings.model, &system, &history, &definitions);
            if last_round {
                body["tool_choice"] = json!("none");
            }
            tools.redact(&mut body)?;
            let response = post_chat_cancellable(settings, &body, cancel, &mut |text| {
                partial.push_str(text);
                on_event(TurnEvent::Text(text.to_string()));
            })?;
            let usage = &response["usage"];
            if let (Some(prompt), Some(completion)) = (usage["prompt_tokens"].as_u64(), usage["completion_tokens"].as_u64()) {
                on_event(TurnEvent::Usage { prompt, completion });
            }
            assistant_reply(&response)
        })();
        let (message, finish) = match reply {
            Ok(reply) => reply,
            Err(error) => {
                if conversation.len() == start && partial.is_empty() {
                    return Err(error);
                }
                if !partial.is_empty() {
                    conversation.push(json!({"role": "assistant", "content": partial}));
                }
                let text = format!("{error:#}");
                let end = if text == CANCELLED { TurnEnd::Stopped } else { TurnEnd::Failed(text) };
                return Ok(ChatTurn { new_messages: conversation.split_off(start), answer: String::new(), end });
            }
        };
        let mut message = message;
        make_call_ids_unique(&mut message, &conversation, round);
        let calls = message["tool_calls"].as_array().cloned().unwrap_or_default();
        if calls.is_empty() || last_round {
            let mut answer = message_text(&message);
            if answer.is_empty() && !last_round {
                return Err(anyhow!("the LLM returned no content"));
            }
            let mut notes = String::new();
            if finish == "length" {
                notes.push_str(CUT_OFF_NOTE);
            }
            if last_round {
                notes.push_str(&limit_note());
            }
            if answer.is_empty() {
                // The tools have done something, so this is no error; the history takes no empty answer.
                notes = notes.trim_start().to_string();
                conversation.push(json!({"role": "assistant", "content": notes.clone()}));
            } else {
                conversation.push(json!({"role": "assistant", "content": answer.clone()}));
            }
            if !notes.is_empty() {
                answer.push_str(&notes);
                on_event(TurnEvent::Text(notes));
            }
            return Ok(ChatTurn { new_messages: conversation.split_off(start), answer, end: TurnEnd::Answered });
        }
        conversation.push(message);
        for call in calls {
            let id = call["id"].as_str().unwrap_or_default().to_string();
            // Every call needs an answer in the history, also the ones "Stop" kept from running.
            let result = if stopped() {
                json!({"error": "not run: the user stopped the answer"})
            } else {
                let name = call["function"]["name"].as_str().unwrap_or_default().to_string();
                let args: Value = call["function"]["arguments"].as_str().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_else(|| json!({}));
                on_event(TurnEvent::ToolStarted { id: id.clone(), name: name.clone(), label: tools.step_label(&name, &args), args: args.clone() });
                let outcome = tools.run_call(&id, &name, &args);
                let failed = outcome.is_err();
                let result = outcome.unwrap_or_else(|err| json!({"error": format!("{err:#}")}));
                on_event(TurnEvent::ToolFinished { id: id.clone(), result: result.clone(), failed });
                result
            };
            conversation.push(json!({"role": "tool", "tool_call_id": id, "content": result.to_string()}));
        }
        if stopped() {
            return Ok(ChatTurn { new_messages: conversation.split_off(start), answer: String::new(), end: TurnEnd::Stopped });
        }
    }
    unreachable!("the last round always returns")
}

/// Some providers number calls from zero in every answer; cards and review notes are matched by
/// id, so a repeated or missing one is replaced.
fn make_call_ids_unique(message: &mut Value, conversation: &[Value], round: usize) {
    let used = |id: &str| conversation.iter().any(|m| m["role"] == "tool" && m["tool_call_id"] == id);
    let Some(calls) = message["tool_calls"].as_array_mut() else { return };
    let mut seen: Vec<String> = Vec::new();
    for (n, call) in calls.iter_mut().enumerate() {
        let mut id = call["id"].as_str().unwrap_or_default().to_string();
        if id.is_empty() || used(&id) || seen.contains(&id) {
            id = format!("{id}_{}_{round}_{n}", conversation.len());
            call["id"] = json!(id);
        }
        seen.push(id);
    }
}

/// Rewrites what the model was told about one tool call, after the user decided on its change.
pub fn mark_tool_result(history: &mut [Value], call_id: &str, review: &str) {
    let Some(message) = history.iter_mut().rev().find(|m| m["role"] == "tool" && m["tool_call_id"] == call_id) else { return };
    let mut result: Value = message["content"].as_str().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_else(|| json!({}));
    if result.is_object() {
        result["review"] = json!(review);
        message["content"] = json!(result.to_string());
    }
}
