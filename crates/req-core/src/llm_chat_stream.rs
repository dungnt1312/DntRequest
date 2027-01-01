//! Assembles a streamed Chat Completions answer (server-sent events): text deltas, tool calls whose
//! name and arguments arrive in pieces, finish reason and token usage. The result has the shape of
//! a non-streaming response, so the rest of the chat reads both the same way.

use anyhow::{Result, anyhow, ensure};
use serde_json::{Value, json};

#[derive(Default)]
struct PartialCall {
    index: Option<u64>,
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
pub struct StreamAssembler {
    content: String,
    calls: Vec<PartialCall>,
    finish: String,
    usage: Value,
    done: bool,
}

impl StreamAssembler {
    /// Feeds the payload of one `data:` line; returns the new answer text it carried.
    pub fn push_data(&mut self, data: &str) -> Result<Option<String>> {
        let data = data.trim();
        if data.is_empty() {
            return Ok(None);
        }
        if data == "[DONE]" {
            self.done = true;
            return Ok(None);
        }
        let chunk: Value = serde_json::from_str(data).map_err(|_| anyhow!("the LLM stream sent data that is not JSON"))?;
        if let Some(error) = chunk.get("error").filter(|e| !e.is_null()) {
            let message = error["message"].as_str().or(error.as_str()).unwrap_or("unknown error");
            return Err(anyhow!("LLM error while answering: {message}"));
        }
        if chunk["usage"].is_object() {
            self.usage = chunk["usage"].clone();
        }
        let Some(choice) = chunk["choices"].get(0) else { return Ok(None) };
        if let Some(finish) = choice["finish_reason"].as_str() {
            self.finish = finish.to_string();
        }
        let delta = &choice["delta"];
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            self.push_call(call);
        }
        let text = delta["content"].as_str().filter(|t| !t.is_empty());
        if let Some(text) = text {
            self.content.push_str(text);
        }
        Ok(text.map(String::from))
    }

    /// Providers name the call by `index`; some omit it, then a new `id` starts a new call.
    fn push_call(&mut self, delta: &Value) {
        let index = delta["index"].as_u64();
        let id = delta["id"].as_str().unwrap_or_default();
        let position = match index {
            Some(index) => self.calls.iter().position(|c| c.index == Some(index)),
            None if id.is_empty() => self.calls.len().checked_sub(1),
            None => self.calls.iter().position(|c| c.id == id),
        };
        let position = position.unwrap_or_else(|| {
            self.calls.push(PartialCall { index, ..Default::default() });
            self.calls.len() - 1
        });
        let call = &mut self.calls[position];
        if call.id.is_empty() {
            call.id = id.to_string();
        }
        // The name is sent once by most providers and repeated whole by some.
        if let Some(name) = delta["function"]["name"].as_str().filter(|n| *n != call.name) {
            call.name.push_str(name);
        }
        match &delta["function"]["arguments"] {
            Value::String(piece) => call.arguments.push_str(piece),
            Value::Object(whole) => call.arguments = Value::Object(whole.clone()).to_string(),
            _ => {}
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// The whole answer. A stream that ended with neither `[DONE]` nor a finish reason was cut.
    pub fn finish(self) -> Result<Value> {
        ensure!(self.done || !self.finish.is_empty(), "the connection closed before the answer was complete");
        let mut message = json!({"role": "assistant", "content": self.content});
        if !self.calls.is_empty() {
            let calls: Vec<Value> = self
                .calls
                .into_iter()
                .enumerate()
                .map(|(n, c)| {
                    let id = if c.id.is_empty() { format!("call_{n}") } else { c.id };
                    json!({"id": id, "type": "function", "function": {"name": c.name, "arguments": c.arguments}})
                })
                .collect();
            message["tool_calls"] = Value::Array(calls);
        }
        Ok(json!({"choices": [{"finish_reason": self.finish, "message": message}], "usage": self.usage}))
    }
}
