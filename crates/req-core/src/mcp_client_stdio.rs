//! MCP over a child process: one JSON message per line on stdin / stdout. A reader and a writer
//! thread keep a hung server from ever blocking the caller past its timeout.

use crate::mcp_client::McpChannel;
use crate::mcp_jsonrpc::{notification, reply_to_server_request, request, response_for};
use crate::mcp_stderr_log::StderrLog;
use crate::mcp_stdio_process::spawn_server;
use anyhow::{Result, anyhow, bail};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const MAX_LINE_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) struct StdioChannel {
    child: Child,
    /// Started through `cmd.exe`, so the server is a grandchild.
    wrapped: bool,
    outgoing: Option<Sender<String>>,
    incoming: Receiver<Value>,
    next_id: u64,
}

fn write_lines(mut stdin: ChildStdin, lines: Receiver<String>) {
    for line in lines {
        if stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush()).is_err() {
            break;
        }
    }
}

/// Lines that are not JSON (stray logging) are ignored. Ends, closing the channel, at EOF.
fn read_lines(stdout: ChildStdout, messages: Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader).take(MAX_LINE_BYTES).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Ok(message) = serde_json::from_slice(&line)
                    && messages.send(message).is_err()
                {
                    break;
                }
            }
        }
    }
}

impl StdioChannel {
    pub(crate) fn spawn(command: &str, args: &[String], env: &BTreeMap<String, String>, log: StderrLog) -> Result<Self> {
        let (mut child, wrapped) = spawn_server(command, args, env)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            bail!("couldn't open the MCP server's stdin/stdout");
        };
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || log.read_from(stderr));
        }
        let (outgoing, lines) = channel();
        let (messages, incoming) = channel();
        std::thread::spawn(move || write_lines(stdin, lines));
        std::thread::spawn(move || read_lines(stdout, messages));
        Ok(Self { child, wrapped, outgoing: Some(outgoing), incoming, next_id: 1 })
    }

    fn send(&self, message: &Value) -> Result<()> {
        let outgoing = self.outgoing.as_ref().ok_or_else(|| anyhow!("the MCP server is closed"))?;
        outgoing.send(format!("{message}\n")).map_err(|_| anyhow!("the MCP server has exited"))
    }
}

impl McpChannel for StdioChannel {
    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&request(id, method, params))?;
        let deadline = Instant::now() + timeout;
        loop {
            // Checked here too: a server flooding unrelated messages must not keep the wait alive.
            if Instant::now() >= deadline {
                bail!("the MCP server didn't answer \"{method}\" within {} seconds", timeout.as_secs_f32());
            }
            match self.incoming.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(message) => {
                    if let Some(result) = response_for(&message, id) {
                        return result;
                    }
                    if let Some(reply) = reply_to_server_request(&message) {
                        self.send(&reply)?;
                    }
                }
                Err(RecvTimeoutError::Timeout) => bail!("the MCP server didn't answer \"{method}\" within {} seconds", timeout.as_secs_f32()),
                Err(RecvTimeoutError::Disconnected) => bail!("the MCP server exited while waiting for \"{method}\""),
            }
        }
    }

    fn notify(&mut self, method: &str, _timeout: Duration) -> Result<()> {
        self.send(&notification(method))
    }
}

impl Drop for StdioChannel {
    fn drop(&mut self) {
        // Closing stdin asks the server to leave; the kill makes sure.
        self.outgoing = None;
        if self.wrapped {
            crate::mcp_stdio_process::kill_tree(self.child.id());
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
