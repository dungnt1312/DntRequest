//! What captures and assertions read from a response: status, headers, cookies, the body as text and
//! as JSON (parsed once).

use crate::http_request_sender::ResponseData;
use crate::json_path_filter::JsonPath;
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::Value;
use std::cell::OnceCell;

/// Larger bodies are not searched.
const MAX_BODY_BYTES: usize = 20 * 1024 * 1024;

pub(crate) struct ResponseValues<'a> {
    pub response: &'a ResponseData,
    /// Every cookie the redirect chain set, oldest first.
    cookies: Vec<(String, String)>,
    /// `Err` = why the body cannot be read.
    text: OnceCell<Result<String, String>>,
    json: OnceCell<Option<Value>>,
}

impl<'a> ResponseValues<'a> {
    pub fn new(response: &'a ResponseData, cookies: Vec<(String, String)>) -> Self {
        Self { response, cookies, text: OnceCell::new(), json: OnceCell::new() }
    }

    pub fn status(&self) -> u16 {
        self.response.status
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.response.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn cookies(&self) -> &[(String, String)] {
        &self.cookies
    }

    fn load(&self) -> Result<String> {
        ensure!(self.response.body_len() <= MAX_BODY_BYTES, "the body is larger than {} MB", MAX_BODY_BYTES / 1024 / 1024);
        let bytes = self.response.full_body().context("the body cannot be read")?;
        Ok(self.response.text_of(&bytes, true).context("the body is not text")?.text.into_owned())
    }

    pub fn text(&self) -> Result<&str> {
        self.text.get_or_init(|| self.load().map_err(|e| format!("{e:#}"))).as_deref().map_err(|e| anyhow!("{e}"))
    }

    pub fn json(&self) -> Result<&Value> {
        let text = self.text()?;
        self.json.get_or_init(|| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()).as_ref().context("the body is not JSON")
    }

    /// The first match.
    pub fn select(&self, path: &JsonPath) -> Result<Option<&Value>> {
        Ok(path.select(self.json()?).into_iter().next())
    }
}
