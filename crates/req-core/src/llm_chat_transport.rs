//! One cancellable Chat Completions call. The HTTP work runs on its own thread so "Stop" is obeyed
//! within one poll interval, even while the provider is silent. The answer is streamed; a provider
//! that refuses `stream` (or `stream_options`) is asked again without it.

use crate::http_body_limit::MAX_LLM_RESPONSE_BYTES;
use crate::llm_chat_protocol::{message_text, open_chat, read_reply};
use crate::llm_chat_stream::StreamAssembler;
use crate::llm_provider_settings::LlmSettings;
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(50);

/// Error text of a stopped call (the UI shows it as a note, not a failure).
pub const CANCELLED: &str = "Stopped";

enum Message {
    Text(String),
    Done(Result<Value>),
}

/// Calls the provider, passing answer text to `on_text` as it arrives, and returns a
/// non-streaming shaped response.
pub fn post_chat_cancellable(settings: &LlmSettings, body: &Value, cancel: &AtomicBool, on_text: &mut dyn FnMut(&str)) -> Result<Value> {
    let (tx, rx) = channel();
    let (settings, body) = (settings.clone(), body.clone());
    std::thread::spawn(move || {
        let result = call(&settings, &body, &tx);
        let _ = tx.send(Message::Done(result));
    });
    loop {
        // Checked before every message: a fast stream must not outrun "Stop".
        ensure!(!cancel.load(Ordering::Relaxed), CANCELLED);
        match rx.recv_timeout(POLL) {
            Ok(Message::Text(text)) => on_text(&text),
            Ok(Message::Done(result)) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(anyhow!("the request to the LLM ended unexpectedly")),
        }
    }
}

/// HTTP statuses a provider answers with when it does not take a field of the request.
fn may_be_refused_field(status: u16) -> bool {
    matches!(status, 400 | 404 | 405 | 415 | 422 | 501)
}

fn call(settings: &LlmSettings, body: &Value, tx: &Sender<Message>) -> Result<Value> {
    let mut streamed = body.clone();
    streamed["stream"] = json!(true);
    streamed["stream_options"] = json!({"include_usage": true});
    let mut response = open_chat(settings, &streamed)?;
    if may_be_refused_field(response.status().as_u16()) {
        let error = read_reply(response).err().map(|e| e.to_string()).unwrap_or_default();
        // First without the usage option (when that is what it names), then without streaming.
        let retried = if error.contains("stream_options") {
            streamed.as_object_mut().map(|o| o.remove("stream_options"));
            Some(open_chat(settings, &streamed)?).filter(|r| !may_be_refused_field(r.status().as_u16()))
        } else {
            None
        };
        response = match retried {
            Some(response) => response,
            None => open_chat(settings, body)?,
        };
    }
    let is_stream = response.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("event-stream"));
    if !response.status().is_success() || !is_stream {
        // Plain JSON: a provider that ignores `stream`, or the fallback without it.
        let reply = read_reply(response)?;
        let text = message_text(&reply["choices"][0]["message"]);
        if !text.is_empty() {
            let _ = tx.send(Message::Text(text));
        }
        return Ok(reply);
    }
    read_events(response, tx)
}

fn read_events(response: impl Read, tx: &Sender<Message>) -> Result<Value> {
    let mut reader = BufReader::new(response.take(MAX_LLM_RESPONSE_BYTES));
    let mut assembler = StreamAssembler::default();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).context("the connection to the LLM broke while answering")? == 0 {
            break;
        }
        let Some(data) = std::str::from_utf8(&line).ok().and_then(|l| l.strip_prefix("data:")) else { continue };
        if let Some(text) = assembler.push_data(data)? {
            // The receiver is gone after "Stop": dropping the response closes the connection.
            tx.send(Message::Text(text)).map_err(|_| anyhow!(CANCELLED))?;
        }
        if assembler.is_done() {
            break;
        }
    }
    assembler.finish()
}
