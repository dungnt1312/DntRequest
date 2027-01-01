//! The last tool calls of the app's own MCP server, in memory only. Arguments and results are not
//! kept: they may hold values that must not be shown again.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

pub const KEPT_CALLS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallOutcome {
    Ok,
    Error,
    /// Refused by the permission settings or by the owner's answer.
    Denied,
}

#[derive(Clone, Debug)]
pub struct ToolCall {
    pub at_ms: u64,
    pub tool: String,
    pub outcome: CallOutcome,
    pub duration_ms: u64,
}

#[derive(Default)]
pub struct McpCallLog {
    calls: Mutex<VecDeque<ToolCall>>,
}

impl McpCallLog {
    pub fn push(&self, call: ToolCall) {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.truncate(KEPT_CALLS - 1);
        calls.push_front(call);
    }

    /// Newest first.
    pub fn recent(&self) -> Vec<ToolCall> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
    }
}
