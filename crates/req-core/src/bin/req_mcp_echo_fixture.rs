//! Test helper: a stdio MCP server with one tool `echo`. First argument selects a mode:
//! `--exit` quits at once, `--silent` reads but never answers, `--two` also offers a tool `wipe`.
//! The tool list is served in two pages and each call is preceded by a notification and a stray log
//! line, to exercise the client. Start-up and every call write a line to stderr, with the value of
//! `ECHO_SECRET` in it, to exercise the log view and its masking.

use req_core::mcp_jsonrpc::{METHOD_NOT_FOUND, PROTOCOL_VERSION, error_response, notification, response};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn tools(two: bool) -> Value {
    let schema = json!({"type": "object", "properties": {
        "text": {"type": "string", "description": "What to echo"},
        "repeat": {"type": "integer", "description": "How many times (default 1)"},
        "upper": {"type": "boolean", "description": "Upper-case the answer"}
    }, "required": ["text"]});
    let mut tools = vec![json!({"name": "echo", "description": "Echoes `text`", "inputSchema": schema})];
    if two {
        tools.push(json!({"name": "wipe", "description": "Pretends to delete everything", "inputSchema": {"type": "object"}}));
    }
    json!({"tools": tools})
}

fn answer(message: &Value, two: bool) -> Option<Value> {
    let id = message.get("id")?;
    let params = &message["params"];
    Some(match message["method"].as_str()? {
        "initialize" => response(id, json!({"protocolVersion": PROTOCOL_VERSION, "capabilities": {"tools": {}}, "serverInfo": {"name": "echo", "version": "1"}})),
        "tools/list" if params["cursor"].is_null() => response(id, json!({"tools": [], "nextCursor": "2"})),
        "tools/list" => response(id, tools(two)),
        "tools/call" => {
            let arguments = &params["arguments"];
            let text = arguments["text"].as_str().unwrap_or_default();
            let env = std::env::var("ECHO_PREFIX").unwrap_or_default();
            let mut out = format!("{env}{text}").repeat(arguments["repeat"].as_u64().unwrap_or(1).clamp(1, 100_000) as usize);
            if arguments["upper"] == true {
                out = out.to_uppercase();
            }
            response(id, json!({"content": [{"type": "text", "text": out}], "isError": text == "fail"}))
        }
        _ => error_response(id, METHOD_NOT_FOUND, "method not found"),
    })
}

fn main() -> std::io::Result<()> {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let secret = std::env::var("ECHO_SECRET").unwrap_or_default();
    eprintln!("echo fixture started (key {secret})");
    if mode == "--exit" {
        eprintln!("exiting on request");
        return Ok(());
    }
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if mode == "--silent" {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        if message["method"] == "tools/call" {
            eprintln!("call {}", message["params"]["name"].as_str().unwrap_or("?"));
            writeln!(out, "not json: log line")?;
            writeln!(out, "{}", notification("notifications/message"))?;
        }
        if let Some(reply) = answer(&message, mode == "--two") {
            writeln!(out, "{reply}")?;
        }
        out.flush()?;
    }
    Ok(())
}
