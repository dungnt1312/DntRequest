//! Shared by the tests of tools that write a lot in one call: a real MCP server, a user who answers, the chat, and
//! what is on disk before and after.

#![allow(dead_code)]

use crate::common::Fixture;
use crate::mcp_common::{Agent, Server};
use req_core::action_summary::ActionSummary;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Every file and folder of the workspace.
pub fn files(f: &Fixture) -> BTreeMap<String, Vec<u8>> {
    fn add(root: &std::path::Path, dir: &std::path::Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
            out.insert(entry.strip_prefix(root).unwrap().display().to_string().replace('\\', "/"), std::fs::read(&entry).unwrap_or_default());
            if entry.is_dir() {
                add(root, &entry, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    add(f.ws.root(), f.ws.root(), &mut out);
    out
}

pub struct Told {
    pub text: String,
    pub failed: bool,
    pub asked: Vec<ActionSummary>,
}

/// One call over MCP; `answer` is asked for every question, and may change things before it says yes.
pub fn over_mcp(f: &Fixture, write: Access, answer: impl Fn() -> bool + Send + Sync + 'static, tool: &str, args: &Value) -> Told {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.summary.clone());
        answer()
    });
    let permissions = McpPermissions { read: Access::Allow, write, send: Access::Allow, delete: Access::Deny };
    let server = Server::start_with(f, McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") }, |ctx| ctx);
    let (text, failed) = Agent::connect(&server, json!({"name": "probe"})).call(tool, args.clone());
    let asked = asked.lock().unwrap().clone();
    Told { text, failed, asked }
}

/// The tools of a chat turn. A question fails the test: with review on, "Apply" is the question.
pub fn chat(f: &Fixture, review: bool, journal: &SharedJournal) -> ChatWriteSession {
    let ctx = ToolContext { confirm_delete: Arc::new(|question| panic!("asked: {question:?}")), ..f.context(Caller::Chat) };
    ChatWriteSession::new(ctx, review, journal.clone(), 1)
}

pub fn lines(summary: &ActionSummary) -> String {
    summary.lines.iter().map(|line| format!("{}{}: {}\n", if line.risk { "! " } else { "" }, line.label, line.text)).collect()
}

pub fn details(summary: &ActionSummary) -> String {
    summary.details.iter().map(|line| format!("{}\n", line.text)).collect()
}
