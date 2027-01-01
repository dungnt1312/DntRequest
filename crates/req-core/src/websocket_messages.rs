//! The messages of one connection: the last ones for the screen, and the text that stands for all
//! of them in the request log.

use std::collections::VecDeque;

pub const MAX_KEPT_MESSAGES: usize = 2_000;
const MAX_KEPT_BYTES: usize = 10 * 1024 * 1024;
/// Written to the log row, from the end.
const MAX_LOGGED: usize = 20;
/// A longer message is logged by its size: cut in the middle it could show half a secret.
const MAX_LOGGED_BYTES: usize = 4 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Sent,
    Received,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebSocketMessage {
    pub at_ms: u64,
    pub direction: Direction,
    /// A sent message as typed, with `{{names}}`; empty for a binary one.
    pub text: String,
    pub bytes: usize,
    pub binary: bool,
}

#[derive(Default)]
pub struct MessageLog {
    pub messages: VecDeque<WebSocketMessage>,
    kept_bytes: usize,
    pub sent: usize,
    pub received: usize,
    pub received_bytes: usize,
    /// Why the connection is over; `None` while it is open.
    pub closed: Option<String>,
}

impl MessageLog {
    pub(crate) fn push(&mut self, message: WebSocketMessage) {
        match message.direction {
            Direction::Sent => self.sent += 1,
            Direction::Received => {
                self.received += 1;
                self.received_bytes += message.bytes;
            }
        }
        self.kept_bytes += message.text.len();
        self.messages.push_back(message);
        while self.messages.len() > MAX_KEPT_MESSAGES || (self.kept_bytes > MAX_KEPT_BYTES && self.messages.len() > 1) {
            self.kept_bytes -= self.messages.pop_front().map_or(0, |message| message.text.len());
        }
    }

    /// Not masked yet.
    pub(crate) fn summary(&self) -> String {
        let end = self.closed.as_deref().unwrap_or("open");
        let mut out = format!("WebSocket: {} message(s) sent, {} received, {end}.", self.sent, self.received);
        for message in self.messages.iter().skip(self.messages.len().saturating_sub(MAX_LOGGED)) {
            let arrow = if message.direction == Direction::Sent { ">" } else { "<" };
            // Of a sent message as typed: the real size would tell how long a secret is.
            let text = match message.binary {
                true => format!("(binary, {} bytes)", message.bytes),
                false if message.text.len() > MAX_LOGGED_BYTES => format!("({} bytes)", message.text.len()),
                false => message.text.clone(),
            };
            out.push_str(&format!("\n{arrow} {text}"));
        }
        out
    }
}
