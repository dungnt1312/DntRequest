//! Text to segments for the JSONPath subset of `json_path_filter`. Every syntax error names the
//! 1-based character position where it was found.

use crate::json_path_filter::{Segment, Selector};
use anyhow::{Result, anyhow};

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, wanted: char) -> bool {
        let found = self.peek() == Some(wanted);
        self.at += usize::from(found);
        found
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn error(&self, message: &str) -> anyhow::Error {
        anyhow!("invalid JSONPath at position {}: {message}", self.at + 1)
    }

    /// The part after `.` or `..`: `*` or a bare key.
    fn dotted(&mut self) -> Result<Selector> {
        if self.eat('*') {
            return Ok(Selector::Wildcard);
        }
        let start = self.at;
        while self.peek().is_some_and(|c| !c.is_whitespace() && !".[]'\"*:()?,".contains(c)) {
            self.at += 1;
        }
        if start == self.at {
            return Err(self.error("expected a key or `*`"));
        }
        Ok(Selector::Key(self.chars[start..self.at].iter().collect()))
    }

    /// The part after `[`, up to and including `]`.
    fn bracket(&mut self) -> Result<Selector> {
        self.skip_spaces();
        let selector = match self.peek() {
            Some('*') => {
                self.at += 1;
                Selector::Wildcard
            }
            Some(quote @ ('\'' | '"')) => Selector::Key(self.quoted(quote)?),
            _ => {
                let start = self.integer()?;
                self.skip_spaces();
                if self.eat(':') {
                    self.skip_spaces();
                    Selector::Slice(start, self.integer()?)
                } else {
                    Selector::Index(start.ok_or_else(|| self.error("expected an index, slice, quoted key or `*`"))?)
                }
            }
        };
        self.skip_spaces();
        if !self.eat(']') {
            return Err(self.error("expected `]`"));
        }
        Ok(selector)
    }

    /// A quoted key; a backslash takes the next character literally.
    fn quoted(&mut self, quote: char) -> Result<String> {
        self.at += 1;
        let mut key = String::new();
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated quoted key")),
                Some(c) if c == quote => break,
                Some('\\') => {
                    self.at += 1;
                    key.push(self.peek().ok_or_else(|| self.error("unterminated quoted key"))?);
                }
                Some(c) => key.push(c),
            }
            self.at += 1;
        }
        self.at += 1;
        Ok(key)
    }

    /// An optional signed integer (slice bounds may be left out).
    fn integer(&mut self) -> Result<Option<i64>> {
        let start = self.at;
        self.eat('-');
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        if start == self.at {
            return Ok(None);
        }
        let text: String = self.chars[start..self.at].iter().collect();
        text.parse().map(Some).map_err(|_| anyhow!("invalid JSONPath at position {}: `{text}` is not a valid index", start + 1))
    }
}

pub(crate) fn parse_segments(path: &str) -> Result<Vec<Segment>> {
    let mut parser = Parser { chars: path.trim_end().chars().collect(), at: 0 };
    parser.skip_spaces();
    if !parser.eat('$') {
        return Err(parser.error("a path starts with `$`"));
    }
    let mut segments = Vec::new();
    while parser.peek().is_some() {
        let (recursive, selector) = if parser.eat('.') {
            let recursive = parser.eat('.');
            if recursive && parser.eat('[') {
                (true, parser.bracket()?)
            } else {
                (recursive, parser.dotted()?)
            }
        } else if parser.eat('[') {
            (false, parser.bracket()?)
        } else {
            return Err(parser.error("expected `.` or `[`"));
        };
        segments.push(Segment { recursive, selector });
    }
    Ok(segments)
}
