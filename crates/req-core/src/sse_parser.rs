//! Cuts a stream into events: `text/event-stream` by its own rules, anything else line by line.

/// A longer event is counted, its text is not kept.
const MAX_EVENT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamEvent {
    pub at_ms: u64,
    /// `message` unless the server names it; empty for a line of a plain stream.
    pub name: String,
    pub id: String,
    pub data: String,
    /// Of the data as received, also when it is too long to keep.
    pub bytes: usize,
}

#[derive(Default)]
pub(crate) struct EventParser {
    /// Each line is an event.
    lines: bool,
    line: Vec<u8>,
    line_bytes: usize,
    after_return: bool,
    started: bool,
    name: String,
    id: String,
    data: Option<String>,
    data_bytes: usize,
}

impl EventParser {
    pub fn new(event_stream: bool) -> Self {
        Self { lines: !event_stream, ..Self::default() }
    }

    /// The events completed by `chunk`. `now`: their time.
    pub fn feed(&mut self, chunk: &[u8], now: u64) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        for &byte in chunk {
            let after_return = std::mem::replace(&mut self.after_return, byte == b'\r');
            match byte {
                // The second half of a `\r\n`, which may arrive in the next chunk.
                b'\n' if after_return => {}
                b'\n' | b'\r' => out.extend(self.end_line(now)),
                _ => {
                    self.line_bytes += 1;
                    if self.line.len() < MAX_EVENT_BYTES {
                        self.line.push(byte);
                    }
                }
            }
        }
        out
    }

    /// The last line of a plain stream needs no line break. An unfinished event does not count.
    pub fn finish(&mut self, now: u64) -> Option<StreamEvent> {
        if self.lines && self.line_bytes > 0 { self.end_line(now) } else { None }
    }

    fn end_line(&mut self, now: u64) -> Option<StreamEvent> {
        let (line, bytes) = (std::mem::take(&mut self.line), std::mem::take(&mut self.line_bytes));
        let text = String::from_utf8_lossy(&line);
        let text = if std::mem::replace(&mut self.started, true) { &text } else { text.trim_start_matches('\u{feff}') };
        if self.lines {
            return (bytes > 0).then(|| StreamEvent { at_ms: now, data: if bytes > line.len() { String::new() } else { text.to_string() }, bytes, ..Default::default() });
        }
        if bytes == 0 {
            let name = std::mem::take(&mut self.name);
            let bytes = std::mem::take(&mut self.data_bytes);
            let data = self.data.take()?;
            return Some(StreamEvent { at_ms: now, name: if name.is_empty() { "message".into() } else { name }, id: self.id.clone(), data: if bytes > MAX_EVENT_BYTES { String::new() } else { data }, bytes });
        }
        let (field, value) = text.split_once(':').unwrap_or((text, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.name = value.to_string(),
            "id" => self.id = value.to_string(),
            "data" => {
                // `data:` and the space are not part of it.
                self.data_bytes += bytes - line.len().min(bytes) + value.len() + usize::from(self.data.is_some());
                let data = self.data.get_or_insert_with(String::new);
                if self.data_bytes <= MAX_EVENT_BYTES {
                    if self.data_bytes > value.len() {
                        data.push('\n');
                    }
                    data.push_str(value);
                }
            }
            // `retry` and comments (an empty name) say nothing to a reader.
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(chunks: &[&str], event_stream: bool) -> Vec<(String, String)> {
        let mut parser = EventParser::new(event_stream);
        let mut events: Vec<StreamEvent> = chunks.iter().flat_map(|chunk| parser.feed(chunk.as_bytes(), 1)).collect();
        events.extend(parser.finish(1));
        events.into_iter().map(|e| (e.name, e.data)).collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn events_are_cut_wherever_the_chunks_end() {
        let text = "\u{feff}: hello\r\nevent: tick\r\ndata: 1\r\ndata:  two: b\r\n\r\ndata\n\nretry: 5\n\nid: 7\ndata:x\r\rdata: unfinished\n";
        let expected = pairs(&[("tick", "1\n two: b"), ("message", ""), ("message", "x")]);
        assert_eq!(all(&[text], true), expected);
        for size in 1..6 {
            let mut parser = EventParser::new(true);
            let events: Vec<_> = text.as_bytes().chunks(size).flat_map(|chunk| parser.feed(chunk, 1)).map(|e| (e.name, e.data)).collect();
            assert_eq!(events, expected, "chunks of {size}");
        }
    }

    #[test]
    fn a_plain_stream_gives_its_lines() {
        assert_eq!(all(&["{\"a\":", "1}\n\n{\"b\":2}"], false), pairs(&[("", "{\"a\":1}"), ("", "{\"b\":2}")]));
    }

    #[test]
    fn too_long_an_event_is_only_counted() {
        for event_stream in [true, false] {
            let mut parser = EventParser::new(event_stream);
            let line = format!("data: {}\n", "x".repeat(2 * MAX_EVENT_BYTES));
            let mut events = parser.feed(line.as_bytes(), 1);
            events.extend(parser.feed(b"\ndata: ok\n\n", 1));
            assert_eq!(events[0].data, "");
            assert!(events[0].bytes >= 2 * MAX_EVENT_BYTES, "{}", events[0].bytes);
            assert!(events[1].data.ends_with("ok"));
        }
    }
}
