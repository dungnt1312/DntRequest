//! A tiny OpenAI-compatible provider on a raw TCP socket, so that server-sent events reach the
//! client piece by piece with real pauses. Shared with the `fake_llm_provider` example.

#![allow(dead_code)]

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone)]
pub enum Reply {
    /// SSE `data:` payloads, sent with `pause` between them, then `[DONE]`.
    Stream { events: Vec<Value>, pause: Duration },
    /// A plain JSON answer with this status.
    Json { status: u16, body: Value },
    /// Stream headers and these events, then silence with the connection open.
    Hang { events: Vec<Value> },
    /// Stream these events and close without `[DONE]` or a finish reason.
    Cut { events: Vec<Value> },
}

pub fn delta(delta: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": delta}]})
}

pub fn finish(reason: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
}

pub fn usage(prompt: u64, completion: u64) -> Value {
    json!({"choices": [], "usage": {"prompt_tokens": prompt, "completion_tokens": completion}})
}

fn words(text: &str) -> impl Iterator<Item = Value> {
    text.split_inclusive(' ').map(|w| delta(json!({"content": w}))).collect::<Vec<_>>().into_iter()
}

/// A streamed text answer, word by word.
pub fn text_answer(text: &str, pause: Duration) -> Reply {
    let events = words(text).chain([finish("stop"), usage(1200, 80)]).collect();
    Reply::Stream { events, pause }
}

/// A streamed round of tool calls (after some text), each call's arguments split in three pieces.
pub fn tool_answer(text: &str, calls: &[(&str, &str, Value)], pause: Duration) -> Reply {
    let mut events: Vec<Value> = words(text).collect();
    for (index, (id, name, args)) in calls.iter().enumerate() {
        let args: Vec<char> = args.to_string().chars().collect();
        events.push(delta(json!({"tool_calls": [{"index": index, "id": id, "type": "function", "function": {"name": name, "arguments": ""}}]})));
        for piece in args.chunks(args.len() / 3 + 1) {
            events.push(delta(json!({"tool_calls": [{"index": index, "function": {"arguments": piece.iter().collect::<String>()}}]})));
        }
    }
    events.extend([finish("tool_calls"), usage(900, 40)]);
    Reply::Stream { events, pause }
}

fn read_request(stream: &TcpStream) -> std::io::Result<Value> {
    let mut reader = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn respond(mut stream: TcpStream, reply: Reply) -> std::io::Result<()> {
    const HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    let mut send = |text: String| stream.write_all(text.as_bytes()).and_then(|()| stream.flush());
    match reply {
        Reply::Json { status, body } => {
            let body = body.to_string();
            send(format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()))
        }
        Reply::Stream { events, pause } => {
            send(HEAD.into())?;
            for event in events {
                std::thread::sleep(pause);
                send(format!("data: {event}\n\n"))?;
            }
            send("data: [DONE]\n\n".into())
        }
        Reply::Hang { events } => {
            send(HEAD.into())?;
            for event in events {
                send(format!("data: {event}\n\n"))?;
            }
            std::thread::sleep(Duration::from_secs(30));
            Ok(())
        }
        Reply::Cut { events } => {
            send(HEAD.into())?;
            events.iter().try_for_each(|event| send(format!("data: {event}\n\n")))
        }
    }
}

/// Serves on `listener`, asking `script` for the reply to each request body.
pub fn serve(listener: TcpListener, mut script: impl FnMut(&Value) -> Reply + Send + 'static) {
    for stream in listener.incoming().flatten() {
        let Ok(body) = read_request(&stream) else { continue };
        let reply = script(&body);
        std::thread::spawn(move || {
            let _ = respond(stream, reply);
        });
    }
}

/// Starts a server answering with `replies` in order; returns its base URL and the bodies it got.
pub fn fake_provider(replies: Vec<Reply>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/v1", listener.local_addr().unwrap().port());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let mut replies = replies.into_iter();
    std::thread::spawn(move || {
        serve(listener, move |body| {
            log.lock().unwrap().push(body.clone());
            replies.next().unwrap_or(Reply::Json { status: 500, body: json!({"error": "script is over"}) })
        });
    });
    (url, seen)
}
