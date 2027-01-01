//! A "Value from response" panel: which number of an answer it charts and how. Picking is one
//! function for the live answer, the stored one and the editor's preview, so all three agree.

use crate::json_path_filter::parse;
use crate::response_credential_headers::is_hidden_header;
use anyhow::{Context, Result, bail, ensure};
use reqwest::header::HeaderName;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_PATH_CHARS: usize = 500;
const MAX_UNIT_CHARS: usize = 16;
/// Longest text read as a number.
const MAX_NUMBER_CHARS: usize = 40;
/// Two weeks.
pub const MAX_BUCKET_MINUTES: u32 = 20_160;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ValueSource {
    /// A JSONPath into the body.
    #[default]
    Body,
    /// A header name.
    Header,
}

/// What becomes of several values in one bucket.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aggregate {
    #[default]
    Last,
    Avg,
    Min,
    Max,
    Sum,
}

impl Aggregate {
    pub const ALL: [Self; 5] = [Self::Last, Self::Avg, Self::Min, Self::Max, Self::Sum];

    pub fn name(self) -> &'static str {
        match self {
            Self::Last => "last",
            Self::Avg => "avg",
            Self::Min => "min",
            Self::Max => "max",
            Self::Sum => "sum",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ValueRule {
    pub source: ValueSource,
    /// JSONPath or header name.
    pub path: String,
    pub aggregate: Aggregate,
    /// `None` = as the range on screen is cut.
    pub bucket_minutes: Option<u32>,
    /// Shown after the number.
    pub unit: String,
}

/// Where the picked text comes from.
pub(crate) struct Answer<'a> {
    /// `None`: no body, or not JSON.
    pub json: Option<&'a Value>,
    pub headers: &'a [(String, String)],
}

impl ValueRule {
    pub fn check(&self) -> Result<()> {
        let path = self.path.trim();
        ensure!(!path.is_empty(), "the panel needs {}", if self.source == ValueSource::Body { "a JSONPath" } else { "a header name" });
        ensure!(path.chars().count() <= MAX_PATH_CHARS, "the path is longer than {MAX_PATH_CHARS} characters");
        match self.source {
            ValueSource::Body => drop(parse(path).with_context(|| format!("JSONPath `{path}`"))?),
            ValueSource::Header => {
                ensure!(HeaderName::from_bytes(path.as_bytes()).is_ok(), "not a header name: {path}");
                ensure!(!is_hidden_header(path), "the header {path} carries a login or session value, which is never stored");
            }
        }
        ensure!(self.unit.chars().count() <= MAX_UNIT_CHARS && !self.unit.chars().any(char::is_control), "the unit must be one short text (at most {MAX_UNIT_CHARS} characters)");
        ensure!(self.bucket_minutes.is_none_or(|m| (1..=MAX_BUCKET_MINUTES).contains(&m)), "the bucket size must be 1 to {MAX_BUCKET_MINUTES} minutes");
        Ok(())
    }

    /// The text of the one value the rule names; `Err` says why there is none.
    pub(crate) fn pick(&self, answer: &Answer) -> Result<String> {
        let path = self.path.trim();
        if self.source == ValueSource::Header {
            return match answer.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case(path)) {
                Some((_, value)) => Ok(value.trim().to_string()),
                None => bail!("the response has no header {path}"),
            };
        }
        let found = parse(path)?.select(answer.json.context("the body is not JSON")?);
        match found[..] {
            [Value::Number(number)] => Ok(number.to_string()),
            [Value::String(text)] => Ok(text.trim().to_string()),
            [_] => bail!("the path finds something that is not a number"),
            [] => bail!("the path finds nothing"),
            _ => bail!("the path finds {} values, one is needed", found.len()),
        }
    }
}

/// Only finite numbers of a sane length: this is the one way a text becomes a stored value.
pub(crate) fn number_of(text: &str) -> Option<f64> {
    let text = text.trim();
    (text.len() <= MAX_NUMBER_CHARS).then(|| text.parse().ok()).flatten().filter(|n: &f64| n.is_finite())
}

/// What the masks of a stored answer look like.
pub(crate) fn is_masked(text: &str) -> bool {
    text.contains("{{") || text.contains(crate::response_credential_headers::REDACTED)
}

/// What the rule finds in a stored (masked) answer, or why it finds nothing. `json` = its body.
pub fn preview(rule: &ValueRule, headers: &[(String, String)], json: Option<&Value>) -> Result<f64, String> {
    let number = || {
        rule.check()?;
        let text = rule.pick(&Answer { json, headers })?;
        ensure!(!is_masked(&text), "hidden: matches a secret");
        number_of(&text).context("the value is not a number")
    };
    number().map_err(|error: anyhow::Error| format!("{error:#}"))
}
