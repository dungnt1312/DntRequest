//! Assertions: what the answer of a request should look like, and the check itself. It compares what
//! may be shown: a secret counts as `{{name}}` on both sides, so "matches" or "less than" on a secret
//! field tells nobody what the value is, while "equals {{token}}" still works (by exact text: another
//! spelling would be a guess nobody recognises). A check never fails the send; what goes wrong is the
//! `error` of its result. How often an agent may compare: `send_gateway_automation`.

use crate::request_captures::{compile, json_path};
use crate::response_credential_headers::redact_credential;
use crate::response_values::ResponseValues;
use crate::secret_mask::SecretSet;
use crate::variable_substitution::{VarMap, substitute};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// Longest text of a value kept with a result.
const MAX_SHOWN_BYTES: usize = 500;
/// Per request, for agents.
pub const MAX_AGENT_ASSERTIONS: usize = 50;
/// Instead of a value that was compared with a secret.
const NOT_SHOWN: &str = "(not shown: compared with a secret)";
pub const VALUE_TYPES: [&str; 7] = ["string", "number", "integer", "boolean", "object", "array", "null"];

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// `200` and `true` are meant as `"200"` and `"true"`.
pub(crate) fn text_or_literal<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(input)? {
        Value::Null => String::new(),
        value => text_of(&value),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssertionSubject {
    #[default]
    Status,
    Header,
    Body,
    /// Milliseconds.
    Time,
    /// Bytes.
    Size,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssertionOperator {
    #[default]
    Equals,
    NotEquals,
    Contains,
    Matches,
    LessThan,
    GreaterThan,
    Exists,
    IsType,
}

impl AssertionOperator {
    pub fn label(self) -> &'static str {
        match self {
            Self::Equals => "equals",
            Self::NotEquals => "does not equal",
            Self::Contains => "contains",
            Self::Matches => "matches",
            Self::LessThan => "is less than",
            Self::GreaterThan => "is greater than",
            Self::Exists => "exists",
            Self::IsType => "is type",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Assertion {
    pub subject: AssertionSubject,
    /// Header name, or JSONPath of the body (empty = the whole body as text).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub operator: AssertionOperator,
    /// May contain `{{variables}}`.
    #[serde(skip_serializing_if = "String::is_empty", deserialize_with = "text_or_literal")]
    pub expected: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl Default for Assertion {
    fn default() -> Self {
        Self { subject: AssertionSubject::Status, path: String::new(), operator: AssertionOperator::Equals, expected: String::new(), enabled: true }
    }
}

/// Masked: safe for agents, the log and reports.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssertionResult {
    /// `status equals 200`.
    pub name: String,
    pub passed: bool,
    pub expected: String,
    /// `None` when there was nothing to compare.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Variables for the expected side: as they are, with secrets by name, and with a stand-in for each
/// secret that is no part of any value.
pub(crate) struct ExpectedValues<'a> {
    pub real: &'a VarMap,
    pub named: &'a VarMap,
    pub bare: &'a VarMap,
}

/// What a check would tell about a secret short enough to be found by trying.
pub(crate) struct Comparison {
    pub secret: String,
    pub candidate: String,
}

/// The value found and what of it may be shown.
struct Actual {
    json: Value,
    real: String,
    shown: String,
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn number(text: &str) -> Result<f64> {
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite()).context("not a number")
}

fn same(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(a), Ok(b)) = (a.trim().parse::<i128>(), b.trim().parse::<i128>()) {
        return a == b;
    }
    match (serde_json::from_str::<Value>(a), serde_json::from_str::<Value>(b)) {
        // `1` and `1.0`, or the same object written with other spaces.
        (Ok(Value::Number(a)), Ok(Value::Number(b))) => a.as_f64() == b.as_f64() && (a.is_f64() || b.is_f64()),
        (Ok(a @ (Value::Object(_) | Value::Array(_))), Ok(b)) => a == b,
        _ => false,
    }
}

fn is_type(value: &Value, wanted: &str) -> bool {
    match wanted {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        _ => value.is_null(),
    }
}

/// A secret and nothing else, as masked.
fn is_one_name(shown: &str) -> bool {
    shown.starts_with("{{") && shown.find("}}") == Some(shown.len().saturating_sub(2))
}

fn shortened(text: &str) -> String {
    let mut end = MAX_SHOWN_BYTES.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end < text.len() { format!("{}...", &text[..end]) } else { text.to_string() }
}

impl Assertion {
    pub fn name(&self) -> String {
        let subject = match self.subject {
            AssertionSubject::Status => "status".to_string(),
            AssertionSubject::Header => format!("header {}", self.path.trim()),
            AssertionSubject::Body if self.path.trim().is_empty() => "body".to_string(),
            AssertionSubject::Body => format!("body {}", self.path.trim()),
            AssertionSubject::Time => "time".to_string(),
            AssertionSubject::Size => "size".to_string(),
        };
        match self.operator {
            AssertionOperator::Exists => format!("{subject} exists"),
            operator => format!("{subject} {} {}", operator.label(), self.expected),
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.subject != AssertionSubject::Header || !self.path.trim().is_empty(), "an assertion on a header needs its name (\"path\")");
        if self.subject == AssertionSubject::Body && !self.path.trim().is_empty() {
            json_path(self.path.trim())?;
        }
        match self.operator {
            AssertionOperator::IsType => ensure!(VALUE_TYPES.contains(&self.expected.trim()) || self.expected.contains("{{"), "unknown type \"{}\": use {}", self.expected.trim(), VALUE_TYPES.join(", ")),
            // With variables it is only known when it runs.
            AssertionOperator::Matches if !self.expected.contains("{{") => drop(compile(&self.expected)?),
            _ => {}
        }
        Ok(())
    }

    fn actual(&self, response: &ResponseValues, secrets: &SecretSet) -> Result<Option<Actual>> {
        let path = self.path.trim();
        let json = match self.subject {
            AssertionSubject::Status => Some(response.status().into()),
            AssertionSubject::Time => Some(response.response.elapsed_ms.into()),
            AssertionSubject::Size => Some(response.response.body_len().into()),
            AssertionSubject::Header => response.header(path).map(Value::from),
            AssertionSubject::Body if path.is_empty() => Some(response.text()?.into()),
            AssertionSubject::Body => response.select(&json_path(path)?)?.cloned(),
        };
        Ok(json.map(|json| {
            let real = text_of(&json);
            let shown = if self.subject == AssertionSubject::Header { redact_credential(path, &real) } else { real.clone() };
            Actual { shown: secrets.mask(&shown), real, json }
        }))
    }

    /// Whether `actual` is as expected; `Err` when the two cannot be compared.
    fn holds(&self, actual: Option<&Actual>, expected: &str, real_expected: Option<&str>) -> Result<bool> {
        let Some(actual) = actual else {
            return match self.operator {
                AssertionOperator::NotEquals => Ok(true),
                AssertionOperator::Exists => Ok(false),
                _ => bail!("there is no such value in the response"),
            };
        };
        // The real values are compared only when the assertion names a secret instead of a value.
        let equal = || real_expected.map_or_else(|| same(&actual.shown, expected), |real| actual.real == real);
        Ok(match self.operator {
            AssertionOperator::Exists => true,
            AssertionOperator::Equals => equal(),
            AssertionOperator::NotEquals => !equal(),
            AssertionOperator::Contains => match &actual.json {
                Value::Array(items) => items.iter().any(|item| same(&text_of(item), expected)) && actual.shown == actual.real || actual.shown.contains(expected),
                _ => actual.shown.contains(expected),
            },
            AssertionOperator::Matches => compile(expected)?.is_match(&actual.shown),
            AssertionOperator::LessThan => number(&actual.shown).context("the actual value")? < number(expected).context("the expected value")?,
            AssertionOperator::GreaterThan => number(&actual.shown).context("the actual value")? > number(expected).context("the expected value")?,
            AssertionOperator::IsType => {
                ensure!(VALUE_TYPES.contains(&expected.trim()), "unknown type \"{}\"", expected.trim());
                is_type(&actual.json, expected.trim())
            }
        })
    }

    /// The expected side without the secrets it names: a secret found in here was written out, or put
    /// together from visible variables.
    pub(crate) fn written_out(&self, values: &ExpectedValues) -> String {
        substitute(&self.expected, values.bare)
    }

    /// `None` = the check tells nothing about a guessable secret. "Contains" and the others see secrets
    /// by name only, so they tell no more than the answer itself.
    pub(crate) fn comparison(&self, response: &ResponseValues, secrets: &SecretSet, values: &ExpectedValues) -> Option<Comparison> {
        if !matches!(self.operator, AssertionOperator::Equals | AssertionOperator::NotEquals) {
            return None;
        }
        let actual = self.actual(response, secrets).ok()??;
        let real = substitute(&self.expected, values.real);
        if actual.real == real {
            // The server has the value itself; an answer that repeats a secret is judged as a whole.
            return None;
        }
        let compare = |secret: &str, candidate: String| Some(Comparison { secret: secret.to_string(), candidate });
        if real != self.written_out(values)
            && let Some(secret) = secrets.find_guessable(&real)
        {
            return compare(secret, actual.real);
        }
        let secret = secrets.find_guessable(&actual.real).filter(|_| is_one_name(&actual.shown))?;
        compare(secret, real)
    }

    pub(crate) fn check(&self, response: &ResponseValues, secrets: &SecretSet, values: &ExpectedValues) -> AssertionResult {
        let (named, real) = (substitute(&self.expected, values.named), substitute(&self.expected, values.real));
        let real = (named != real).then_some(real);
        let shown = secrets.mask(&named);
        // `{{a}}{{b}}` that makes a secret is not shown as that secret.
        let assembled = secrets.find(&self.written_out(values)).is_some();
        let expected = if assembled { secrets.mask(&self.expected) } else { shown.clone() };
        let mut result = AssertionResult { name: shortened(&secrets.mask(&self.name())), expected: shortened(&expected), ..Default::default() };
        let outcome = self.actual(response, secrets).and_then(|actual| {
            result.actual = actual.as_ref().map(|a| if real.is_some() && !is_one_name(&a.shown) { NOT_SHOWN.to_string() } else { shortened(&a.shown) });
            self.holds(actual.as_ref(), &shown, real.as_deref())
        });
        match outcome {
            Ok(passed) => result.passed = passed,
            Err(error) => result.error = Some(secrets.mask(&format!("{error:#}"))),
        }
        result
    }

    /// Without the texts of the assertion: the mask would mark a guess in them.
    pub(crate) fn refused(&self, why: &str) -> AssertionResult {
        AssertionResult { name: "assertion".into(), error: Some(why.to_string()), ..Default::default() }
    }

    /// For a response nobody may see (`why`).
    pub(crate) fn withheld(&self, secrets: &SecretSet, why: &str) -> AssertionResult {
        AssertionResult { name: shortened(&secrets.mask(&self.name())), error: Some(why.to_string()), ..Default::default() }
    }
}
