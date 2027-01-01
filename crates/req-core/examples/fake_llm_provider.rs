//! A scripted OpenAI-compatible provider on 127.0.0.1, to try the chat UI without a real key:
//! `cargo run -p req-core --example fake_llm_provider -- 18111`, then set the chat's Base URL to
//! `http://127.0.0.1:18111/v1` (any model name).
//!
//! A question makes it save two requests; the follow-up is a streamed text answer. A question with
//! "slowly" in it streams a long answer for a minute (to watch streaming and "Stop").

#[path = "../tests/common/fake_llm_stream.rs"]
mod fake_llm_stream;

use fake_llm_stream::{Reply, serve, text_answer, tool_answer};
use serde_json::{Value, json};
use std::net::TcpListener;
use std::time::Duration;

fn reply(body: &Value) -> Reply {
    let Some(last) = body["messages"].as_array().and_then(|m| m.last()) else { return text_answer("No messages.", Duration::ZERO) };
    let pause = Duration::from_millis(15);
    if last["role"] == "tool" {
        return text_answer("I prepared **two changes** for the `shop` collection:\n\n- `shop/users/list` now asks for 50 users and accepts JSON\n- `shop/users/create` is a new `POST` request\n\nReview them above, then press *Apply*.", pause);
    }
    if last["content"].to_string().contains("slowly") {
        let long = "Streaming works word by word. ".repeat(60);
        return text_answer(&long, Duration::from_millis(200));
    }
    let list = json!({"path": "shop/users/list", "request": {"url": "{{base_url}}/users", "params": [{"key": "limit", "value": "50"}], "headers": [{"key": "Accept", "value": "application/json"}]}});
    let create = json!({"path": "shop/users/create", "request": {"method": "POST", "url": "{{base_url}}/users", "body": {"type": "raw", "content_type": "application/json", "text": "{\"name\":\"Ada\"}"}}});
    tool_answer("I will update the list request and add a create request. ", &[("call_list", "save_request", list), ("call_create", "save_request", create)], pause)
}

fn main() -> std::io::Result<()> {
    let port = std::env::args().nth(1).unwrap_or_else(|| "18111".into());
    let listener = TcpListener::bind(format!("127.0.0.1:{port}"))?;
    println!("fake provider on http://127.0.0.1:{port}/v1");
    serve(listener, reply);
    Ok(())
}
