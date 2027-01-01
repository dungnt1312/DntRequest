//! The events of a running answer: read as they come, the last ones kept for the screen, and in
//! the end one summary, which is all the request log gets. Only the user's own sends use it;
//! a collection run reads a stream for a limited time instead.

use crate::app_paths::now_ms;
use crate::content_encoding::ContentEncoding;
use crate::http_transfer::CANCELLED;
use crate::sse_parser::EventParser;
use reqwest::header::{CONTENT_TYPE, HeaderMap};
use std::collections::VecDeque;
use std::io::{BufReader, Read};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub use crate::sse_parser::StreamEvent;

pub const MAX_KEPT_EVENTS: usize = 2_000;
const MAX_KEPT_BYTES: usize = 10 * 1024 * 1024;
/// A longer event is described by its size: cut in the middle it could show half a secret, which
/// no mask would recognise.
const MAX_SUMMARY_EVENT_BYTES: usize = 4 * 1024;

#[derive(Default)]
pub struct EventLog {
    /// Status of the answer once it turned out to be a stream.
    pub status: Option<u16>,
    pub events: VecDeque<StreamEvent>,
    kept_bytes: usize,
    /// All of them, also those no longer kept.
    pub total: usize,
    pub bytes: usize,
}

impl EventLog {
    fn push(&mut self, event: StreamEvent) {
        self.total += 1;
        self.kept_bytes += event.data.len();
        self.events.push_back(event);
        while self.events.len() > MAX_KEPT_EVENTS || (self.kept_bytes > MAX_KEPT_BYTES && self.events.len() > 1) {
            self.kept_bytes -= self.events.pop_front().map_or(0, |event| event.data.len());
        }
    }
}

/// Shared by the sending thread and the screen.
#[derive(Clone, Default)]
pub struct StreamWatch {
    log: Arc<Mutex<EventLog>>,
    /// Shows any answer line by line, not only `text/event-stream`.
    pub(crate) any_type: bool,
}

impl StreamWatch {
    pub fn new(any_type: bool) -> Self {
        Self { log: Arc::default(), any_type }
    }

    /// The answer so far is dropped; the next one comes from a second request.
    pub(crate) fn restart(&self) {
        *self.log() = EventLog::default();
    }

    pub fn log(&self) -> MutexGuard<'_, EventLog> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Most of a stream that a collection run reads.
const MAX_RUN_STREAM_BYTES: u64 = 1024 * 1024;

/// For a run, which cannot wait for a stream without an end: the events as text until the server ends
/// it, `body` fails (its time is up) or the size limit. `true` = more was to come. An event that is
/// not complete is left out: half a secret would be recognised by no mask.
pub(crate) fn read_complete_events(headers: &HeaderMap, body: impl Read) -> (Vec<u8>, bool) {
    let mut events = Vec::new();
    let ended = unpacked(headers, body).take(MAX_RUN_STREAM_BYTES).read_to_end(&mut events).is_ok() && (events.len() as u64) < MAX_RUN_STREAM_BYTES;
    if !ended {
        let end_after = |blank: &[u8]| events.windows(blank.len()).rposition(|part| part == blank).map(|at| at + blank.len());
        let complete = [&b"\n\n"[..], b"\r\n\r\n", b"\r\r"].into_iter().filter_map(end_after).max().unwrap_or(0);
        events.truncate(complete);
    }
    (events, !ended)
}

/// What is known of a finished stream.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamTotals {
    pub events: usize,
    pub bytes: usize,
}

pub(crate) fn is_event_stream(headers: &HeaderMap) -> bool {
    headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.split(';').next().unwrap_or_default().trim().eq_ignore_ascii_case("text/event-stream"))
}

fn shown(event: &StreamEvent) -> String {
    let data = if event.bytes > MAX_SUMMARY_EVENT_BYTES { format!("({} bytes)", event.bytes) } else { event.data.clone() };
    if event.name.is_empty() { data } else { format!("[{}] {data}", event.name) }
}

fn unpacked<'a>(headers: &HeaderMap, body: impl Read + 'a) -> Box<dyn Read + 'a> {
    match ContentEncoding::of(headers) {
        Some(encoding) => encoding.unpack(BufReader::new(body)),
        None => Box::new(body),
    }
}

/// Reads until the server ends the stream, the connection breaks or the user stops it: each is a
/// normal end. Returns the summary that stands for the body.
pub(crate) fn read_stream(headers: &HeaderMap, body: impl Read, status: u16, watch: &StreamWatch) -> (String, StreamTotals) {
    let mut source = unpacked(headers, body);
    let mut parser = EventParser::new(is_event_stream(headers));
    let mut first: Option<StreamEvent> = None;
    let mut chunk = vec![0u8; 16 * 1024];
    watch.log().status = Some(status);
    let end = loop {
        let (events, end) = match source.read(&mut chunk) {
            Ok(0) => (parser.finish(now_ms()).into_iter().collect(), Some("ended by the server")),
            Ok(read) => {
                watch.log().bytes += read;
                (parser.feed(&chunk[..read], now_ms()), None)
            }
            // The error may name the address, which may hold a key.
            Err(error) => (Vec::new(), Some(if error.to_string() == CANCELLED { "stopped by the user" } else { "the connection broke" })),
        };
        let mut log = watch.log();
        for event in events {
            first.get_or_insert_with(|| event.clone());
            log.push(event);
        }
        if let Some(end) = end {
            break end;
        }
    };
    let log = watch.log();
    let totals = StreamTotals { events: log.total, bytes: log.bytes };
    let mut summary = format!("Stream of {} event(s), {} bytes, {end}.", totals.events, totals.bytes);
    if let Some(first) = &first {
        summary.push_str(&format!("\n\nFirst event:\n{}", shown(first)));
    }
    if let Some(last) = log.events.back().filter(|_| log.total > 1) {
        summary.push_str(&format!("\n\nLast event:\n{}", shown(last)));
    }
    (summary, totals)
}
