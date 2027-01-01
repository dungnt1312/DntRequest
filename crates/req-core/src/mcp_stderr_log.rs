//! The last lines a stdio MCP server wrote to stderr, kept for the manager's log view. Values the
//! owner configured (env variables, headers) are replaced before a line or an error is stored.

use crate::mcp_server_config_store::{McpServerConfig, McpTransport};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::sync::{Arc, Mutex, PoisonError};

pub const MAX_LINES: usize = 200;
const MAX_LINE_BYTES: u64 = 2_000;
/// Shorter values ("1", "on") would blank ordinary words.
const MIN_SECRET_CHARS: usize = 4;
pub const HIDDEN: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// Cheap to clone; all clones share the lines.
#[derive(Clone, Default)]
pub struct StderrLog {
    lines: Arc<Mutex<VecDeque<String>>>,
    secrets: Arc<Vec<String>>,
}

impl StderrLog {
    pub fn for_server(cfg: &McpServerConfig) -> Self {
        let values = match &cfg.transport {
            McpTransport::Stdio { env, .. } => env,
            McpTransport::Http { headers, .. } => headers,
        };
        let mut secrets: Vec<String> = values
            .values()
            // "Bearer <token>": the token alone must be caught too.
            .flat_map(|v| std::iter::once(v.as_str()).chain(v.split_once(' ').map(|(_, rest)| rest.trim())))
            .filter(|v| v.chars().count() >= MIN_SECRET_CHARS)
            .map(String::from)
            .collect();
        // Longest first, so a whole value wins over a part of it.
        secrets.sort_by_key(|v| std::cmp::Reverse(v.len()));
        Self { lines: Arc::default(), secrets: Arc::new(secrets) }
    }

    pub fn scrub(&self, text: &str) -> String {
        self.secrets.iter().fold(text.to_string(), |text, secret| text.replace(secret.as_str(), HIDDEN))
    }

    pub fn push(&self, line: &str) {
        let line = self.scrub(line);
        let mut lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        if lines.len() == MAX_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    /// Oldest first.
    pub fn tail(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
    }

    /// Reads until the stream ends; a very long line is split.
    pub(crate) fn read_from(&self, stream: impl Read) {
        let mut reader = BufReader::new(stream);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            match (&mut reader).take(MAX_LINE_BYTES).read_until(b'\n', &mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(_) => self.push(String::from_utf8_lossy(&bytes).trim_end()),
            }
        }
    }
}
