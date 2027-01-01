//! Waits on 127.0.0.1 for the browser to come back from the sign-in page with the code.

use anyhow::{Context, Result, bail};
use reqwest::Url;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(50);
/// A connection that says nothing must not hold up the real one.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_HEAD_BYTES: usize = 16 * 1024;
const CALLBACK: &str = "/callback";

pub(crate) struct RedirectListener {
    listener: TcpListener,
    pub redirect_uri: String,
}

impl RedirectListener {
    /// On a random free port, reachable from this machine only.
    pub fn open() -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).context("couldn't wait for the browser on 127.0.0.1")?;
        listener.set_nonblocking(true)?;
        let redirect_uri = format!("http://127.0.0.1:{}{CALLBACK}", listener.local_addr()?.port());
        Ok(Self { listener, redirect_uri })
    }

    /// The code. Requests without the right `state` are turned away and do not end the wait: any
    /// page open in the browser can make them.
    pub fn wait_for_code(self, state: &str, timeout: Duration, cancel: &AtomicBool) -> Result<String> {
        let until = Instant::now() + timeout;
        loop {
            if cancel.load(Ordering::Relaxed) {
                bail!("Cancelled");
            }
            if Instant::now() >= until {
                bail!("nobody signed in within {} minutes", timeout.as_secs() / 60);
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = answer(stream, state) {
                        return answer;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => std::thread::sleep(POLL),
                // One failed connection says nothing about the next.
                Err(_) => std::thread::sleep(POLL),
            }
        }
    }
}

fn request_target(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(READ_TIMEOUT)).ok()?;
    let until = Instant::now() + READ_TIMEOUT;
    let (mut head, mut chunk) = (Vec::new(), [0u8; 2048]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).ok().filter(|read| *read > 0)?;
        head.extend_from_slice(&chunk[..read]);
        if head.len() > MAX_HEAD_BYTES || Instant::now() > until {
            return None;
        }
    }
    let head = String::from_utf8(head).ok()?;
    let mut line = head.lines().next()?.split(' ');
    (line.next() == Some("GET")).then_some(())?;
    line.next().map(String::from)
}

fn page(stream: &mut TcpStream, status: &str, text: &str) {
    let body = format!("<!doctype html><meta charset=\"utf-8\"><title>DntRequest</title><p style=\"font:16px sans-serif;margin:3em\">{text}</p>");
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}", body.len());
}

/// `None` = not the answer that is waited for.
fn answer(mut stream: TcpStream, state: &str) -> Option<Result<String>> {
    let target = request_target(&mut stream)?;
    let url = Url::parse("http://127.0.0.1").ok()?.join(&target).ok()?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    if url.path() != CALLBACK || query.get("state").map(String::as_str) != Some(state) {
        page(&mut stream, "404 Not Found", "This is not the sign-in DntRequest is waiting for.");
        return None;
    }
    if let Some(code) = query.get("code").filter(|code| !code.is_empty()) {
        page(&mut stream, "200 OK", "Signed in. You can close this tab and go back to DntRequest.");
        return Some(Ok(code.clone()));
    }
    page(&mut stream, "200 OK", "The sign-in did not succeed. DntRequest shows the reason.");
    let reason = query.get("error_description").or_else(|| query.get("error")).map_or("no reason given", String::as_str);
    Some(Err(anyhow::anyhow!("the server refused the sign-in: {}", reason.chars().filter(|c| !c.is_control()).take(300).collect::<String>())))
}
