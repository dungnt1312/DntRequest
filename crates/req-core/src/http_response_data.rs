//! What came back from a send, and how its body is shown.

use crate::event_stream_log::StreamTotals;
use crate::response_body_reader::BodyFile;
use serde::de::IgnoredAny;
use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

/// One redirect the client followed: `url` answered `status` and pointed further.
#[derive(Clone, Debug, PartialEq)]
pub struct RedirectHop {
    pub status: u16,
    pub url: String,
}

#[derive(Clone, Debug, Default)]
pub struct ResponseData {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    /// The whole body, or only its start when `file` holds the rest.
    pub body: Vec<u8>,
    /// Total time, including reading the body.
    pub elapsed_ms: u64,
    /// Until the response headers arrived (DNS, connect, TLS and server time).
    pub ttfb_ms: u64,
    /// `HTTP/1.1`, `HTTP/2.0`.
    pub http_version: String,
    /// The URL that gave this response (the last one of a redirect chain).
    pub final_url: String,
    pub redirects: Vec<RedirectHop>,
    /// The certificate of an https server was not checked (request setting).
    pub tls_unverified: bool,
    /// Response headers as `name: value` lines; HTTP/2 sends them packed, so smaller on the wire.
    pub header_bytes: usize,
    /// Body bytes received before unpacking; `None` when it was not compressed.
    pub wire_bytes: Option<usize>,
    /// A large body on disk, removed with the last copy of the response.
    pub file: Option<Arc<BodyFile>>,
    /// Set for a streamed answer; `body` is then its summary.
    pub stream: Option<StreamTotals>,
    /// An event stream was still open when a collection run stopped reading; `body` is what had come.
    pub stream_cut: bool,
    /// The declared charset is not used, since it would disguise a secret (`response_charset`).
    pub charset_refused: bool,
    /// Neither the charset nor the plain bytes can be shown to anybody but the user, for the same reason.
    pub text_withheld: bool,
}

impl ResponseData {
    /// Size of the whole (unpacked) body.
    pub fn body_len(&self) -> usize {
        if let Some(stream) = &self.stream {
            return stream.bytes;
        }
        self.file.as_ref().map_or(self.body.len(), |f| f.len)
    }

    /// The whole body; reads the file of a large one, so call it off the UI thread.
    pub fn full_body(&self) -> std::io::Result<Cow<'_, [u8]>> {
        match &self.file {
            Some(file) => std::fs::read(&file.path).map(Cow::Owned),
            None => Ok(Cow::Borrowed(&self.body)),
        }
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        match &self.file {
            // Not `fs::copy`: it can't open a file that is held for deletion.
            Some(file) => std::io::copy(&mut std::fs::File::open(&file.path)?, &mut std::fs::File::create(path)?).map(drop),
            None => std::fs::write(path, &self.body),
        }
    }

    /// Every value of the header, in order.
    pub fn header_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// `head_text` to keep.
    pub fn body_text(&self) -> Option<String> {
        self.head_text().map(Cow::into_owned)
    }

    /// Indented JSON when the body parses as JSON, else the text as is.
    pub fn pretty_body(&self) -> Option<String> {
        let text = self.body_text()?;
        let json = text.trim_start_matches('\u{feff}').trim();
        match serde_json::from_str::<IgnoredAny>(json) {
            Ok(_) => Some(indent_json(json)),
            Err(_) => Some(text),
        }
    }

    /// `Content-Type` without parameters, lower-cased.
    pub fn content_type(&self) -> Option<String> {
        let (_, value) = self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type"))?;
        Some(value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase())
    }
}

/// Re-indents already validated JSON without re-serializing it, so key order and long numbers
/// stay exactly as the server sent them.
pub(crate) fn indent_json(json: &str) -> String {
    let mut out = String::with_capacity(json.len() * 2);
    let mut depth = 0usize;
    let (mut in_string, mut escaped) = (false, false);
    let mut chars = json.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                while chars.next_if(|n| n.is_ascii_whitespace()).is_some() {}
                match chars.next_if(|n| matches!(n, '}' | ']')) {
                    Some(close) => out.push(close),
                    None => {
                        depth += 1;
                        newline(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_ascii_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}
