//! Just enough HTTP/1.1 for the loopback MCP server: one request per connection, read in two
//! steps so that nothing but the headers is read before the caller has accepted them.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

const MAX_HEAD_BYTES: usize = 16 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// A whole head must arrive within this: nobody has shown a token yet, and slots are few.
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
/// The same for a whole body.
const BODY_DEADLINE: Duration = Duration::from_secs(15);
const LINGER: Duration = Duration::from_millis(300);
const LINGER_BYTES: usize = 64 * 1024;

pub(crate) struct Head {
    pub method: String,
    pub path: String,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
}

impl Head {
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter(move |(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    pub fn first(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

pub(crate) struct Connection {
    reader: BufReader<TcpStream>,
}

impl Connection {
    pub fn new(stream: TcpStream) -> std::io::Result<Self> {
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        stream.set_write_timeout(Some(READ_TIMEOUT))?;
        Ok(Self { reader: BufReader::new(stream) })
    }

    /// Request line and headers; `None` for anything malformed, too long or too slow.
    pub fn read_head(&mut self) -> Option<Head> {
        let deadline = Instant::now() + HEAD_DEADLINE;
        let mut left = MAX_HEAD_BYTES;
        let mut line = || -> Option<String> {
            let mut bytes = Vec::new();
            // Piece by piece, so a sender of one byte at a time meets the deadline too.
            while bytes.last() != Some(&b'\n') {
                let wait = deadline.checked_duration_since(Instant::now()).filter(|wait| !wait.is_zero() && bytes.len() < left)?;
                self.reader.get_ref().set_read_timeout(Some(wait)).ok()?;
                let ready = self.reader.fill_buf().ok().filter(|ready| !ready.is_empty())?;
                let end = ready.iter().position(|b| *b == b'\n').map_or(ready.len(), |at| at + 1).min(left - bytes.len());
                bytes.extend_from_slice(&ready[..end]);
                self.reader.consume(end);
            }
            bytes.pop();
            left -= (bytes.len() + 1).min(left);
            String::from_utf8(bytes).ok().map(|s| s.trim_end_matches('\r').to_string())
        };
        let request_line = line()?;
        let mut parts = request_line.split(' ');
        let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
        parts.next().filter(|v| v.starts_with("HTTP/1."))?;
        let mut headers = Vec::new();
        loop {
            let header = line()?;
            if header.is_empty() {
                return Some(Head { method, path, headers });
            }
            let (name, value) = header.split_once(':')?;
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }

    /// Exactly `length` bytes. `send_continue` answers an `Expect: 100-continue` first.
    pub fn read_body(&mut self, length: usize, send_continue: bool) -> Option<Vec<u8>> {
        if send_continue {
            self.reader.get_mut().write_all(b"HTTP/1.1 100 Continue\r\n\r\n").ok()?;
        }
        self.reader.get_ref().set_read_timeout(Some(READ_TIMEOUT)).ok()?;
        let deadline = Instant::now() + BODY_DEADLINE;
        let mut body = vec![0; length];
        let mut read = 0;
        while read < length {
            match self.reader.read(&mut body[read..]) {
                Ok(n) if n > 0 && Instant::now() <= deadline => read += n,
                _ => return None,
            }
        }
        Some(body)
    }

    /// Sends the answer and closes.
    pub fn respond(mut self, status: u16, extra: &[(&str, &str)], body: &[u8]) {
        let reason = match status {
            200 => "OK",
            202 => "Accepted",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            411 => "Length Required",
            413 => "Payload Too Large",
            _ => "Error",
        };
        let mut head = format!("HTTP/1.1 {status} {reason}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (name, value) in extra {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        let stream = self.reader.get_mut();
        // The client may already have gone; there is nobody left to tell.
        if stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body)).is_err() {
            return;
        }
        let _ = stream.shutdown(Shutdown::Write);
        // Closing with unread input makes Windows reset the connection and lose the answer, so a
        // little is thrown away first: a fixed buffer, bounded in bytes and time.
        let _ = stream.set_read_timeout(Some(LINGER));
        let deadline = Instant::now() + LINGER;
        let (mut sink, mut dropped) = ([0u8; 4096], 0);
        while dropped < LINGER_BYTES && Instant::now() < deadline {
            match stream.read(&mut sink) {
                Ok(n) if n > 0 => dropped += n,
                _ => break,
            }
        }
    }
}
