//! Captures: "take this from the answer and keep it as a variable". The rule as saved with the
//! request, and how a value is read. A captured value is a secret (but for those of
//! `readable_captured_value`), so nothing here may put one into an error text.
//!
//! A regex only ever sees the text with every known secret as `{{name}}`: whether a pattern matches
//! would otherwise tell an agent, bit by bit, what a secret looks like.

use std::collections::{BTreeMap, BTreeSet};
use crate::json_path_filter::JsonPath;
use crate::response_credential_headers::is_hidden_header;
use crate::response_values::ResponseValues;
use crate::secret_mask::SecretSet;
use crate::variable_substitution::{VarMap, ensure_own_name, ensure_variable_name, substitute, tokens};
use anyhow::{Context, Result, anyhow, bail, ensure};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Longest value kept.
const MAX_VALUE_BYTES: usize = 16 * 1024;
/// Per request, whoever sends it.
pub const MAX_CAPTURES: usize = 50;
const MAX_REGEX_BYTES: usize = 1 << 20;

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureSource {
    #[default]
    Body,
    Header,
    Status,
    Cookie,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureScope {
    /// A secret variable of the environment the request was sent with.
    #[default]
    Environment,
    /// Only for the later requests of the same run.
    Run,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub from: CaptureSource,
    /// JSONPath, header name or cookie name; an empty JSONPath is the whole body as text.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// Takes group 1 (or the whole match) of the value.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub regex: String,
    /// Variable name.
    pub into: String,
    pub scope: CaptureScope,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl Default for Capture {
    fn default() -> Self {
        Self { from: CaptureSource::Body, path: String::new(), regex: String::new(), into: String::new(), scope: CaptureScope::Environment, enabled: true }
    }
}

pub(crate) fn compile(pattern: &str) -> Result<Regex> {
    // The message of the regex crate draws the pattern over several lines; the last one says why.
    RegexBuilder::new(pattern).size_limit(MAX_REGEX_BYTES).build().map_err(|e| anyhow!("invalid regex: {}", e.to_string().lines().last().unwrap_or_default().trim()))
}

pub(crate) fn json_path(path: &str) -> Result<JsonPath> {
    crate::json_path_filter::parse(path).with_context(|| format!("invalid JSONPath \"{path}\""))
}

impl Capture {
    /// Enabled and complete enough to do something.
    pub fn is_active(&self) -> bool {
        self.enabled && !self.into.trim().is_empty()
    }

    /// Remembering such a rule would hide every later answer completely.
    pub(crate) fn takes_whole_body(&self) -> bool {
        self.from == CaptureSource::Body && self.path.trim().is_empty() && self.regex.is_empty()
    }

    /// What is wrong with the rule, before anything is sent.
    pub fn validate(&self) -> Result<()> {
        let into = self.into.trim();
        ensure!(!into.is_empty(), "a capture needs the name of a variable (\"into\")");
        ensure_variable_name(into)?;
        ensure_own_name(into)?;
        match self.from {
            CaptureSource::Header | CaptureSource::Cookie => ensure!(!self.path.trim().is_empty(), "the capture into \"{into}\" needs the name of a header or cookie"),
            CaptureSource::Body if !self.path.trim().is_empty() => drop(json_path(self.path.trim())?),
            _ => {}
        }
        if !self.regex.is_empty() {
            compile(&self.regex)?;
        }
        Ok(())
    }

    fn whole(&self, response: &ResponseValues) -> Result<String> {
        let path = self.path.trim();
        match self.from {
            CaptureSource::Status => Ok(response.status().to_string()),
            CaptureSource::Header if is_hidden_header(path) => {
                // Nobody is told what is in such a header, so nobody may probe it with a pattern.
                ensure!(self.regex.is_empty(), "the header \"{path}\" holds a credential: capture it without a regex (a leading \"Bearer \" is dropped), or a cookie by its name");
                let value = response.header(path).with_context(|| format!("the response has no header \"{path}\""))?.trim();
                Ok(value.split_once(' ').filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")).map_or(value, |(_, token)| token).to_string())
            }
            CaptureSource::Header => response.header(path).map(String::from).with_context(|| format!("the response has no header \"{path}\"")),
            CaptureSource::Cookie => response.cookie(path).map(String::from).with_context(|| format!("the response sets no cookie \"{path}\"")),
            CaptureSource::Body if path.is_empty() => Ok(response.text()?.to_string()),
            CaptureSource::Body => match response.select(&json_path(path)?)? {
                None => bail!("nothing in the body matches {path}"),
                Some(Value::String(text)) => Ok(text.clone()),
                Some(Value::Number(number)) => Ok(number.to_string()),
                Some(Value::Object(_) | Value::Array(_)) => bail!("{path} is not a single value"),
                Some(Value::Null | Value::Bool(_)) => bail!("{path} is empty or true / false, which cannot be kept as a secret"),
            },
        }
    }

    /// The value this rule takes. `known` hides the secrets in what the regex sees, `values` gives
    /// them back when the match is one.
    pub(crate) fn read(&self, response: &ResponseValues, known: &SecretSet, values: &KnownValues) -> Result<String> {
        self.validate()?;
        let mut value = self.whole(response)?;
        if !self.regex.is_empty() {
            let shown = known.mask(&value);
            let found = compile(&self.regex)?.captures(&shown).and_then(|c| c.get(1).or_else(|| c.get(0)).map(|m| m.as_str().to_string()));
            let found = found.with_context(|| format!("the regex does not match{}", if shown == value { "" } else { " (it sees known secrets as {{name}})" }))?;
            // `{{name}}` stands for a value only where the mask put it. In a text that came with such
            // names nobody can tell the two apart.
            ensure!(shown == value || !tokens(&value).iter().any(|(_, name)| values.contains_key(*name)), "the response itself holds {{{{names}}}} of variables, so a regex cannot be used on it");
            value = if shown == value { found } else { substitute(&found, &values_in(&value, &found, values)?) };
        }
        let value = value.trim().to_string();
        ensure!(!value.is_empty(), "the value is empty");
        ensure!(value.len() <= MAX_VALUE_BYTES, "the value is longer than {} KB", MAX_VALUE_BYTES / 1024);
        // Masking such a word would mangle every answer.
        ensure!(!["true", "false", "null", "none"].contains(&value.to_ascii_lowercase().as_str()), "\"{}\" would get a value too common to keep as a secret", self.into.trim());
        Ok(value)
    }
}

/// All values known under a name: an old token and the new one, or a variable of the run beside the
/// one of the environment.
pub(crate) type KnownValues = BTreeMap<String, BTreeSet<String>>;

/// The one value each `{{name}}` in `found` stands for in `text`, which the mask hid it from.
fn values_in(text: &str, found: &str, known: &KnownValues) -> Result<VarMap> {
    let mut values = VarMap::new();
    for (_, name) in tokens(found) {
        let Some(candidates) = known.get(name) else { continue };
        let here: Vec<&String> = candidates.iter().filter(|value| text.contains(value.as_str())).collect();
        let [value] = here.as_slice() else { bail!("the match holds \"{name}\" in a form that cannot be told apart; use a JSONPath or a header instead of a regex") };
        values.insert(name.to_string(), value.to_string());
    }
    Ok(values)
}

/// What became of one capture; never the value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptureResult {
    pub into: String,
    pub scope: CaptureScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Why the value was left out on purpose; the request does not fail for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// The value was kept, but not as a secret, and why (`readable_captured_value`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The value was left out because the user has not confirmed the capture (`capture_approvals`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_confirmation: bool,
    /// No capture of the request: a hook wants to write it (`HookTrail::waiting_writes`). Whether one did may depend on a
    /// secret, so no agent is told.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hook: bool,
}

/// Those an agent may know of.
pub(crate) fn captures_for_agents(captures: &[CaptureResult]) -> Vec<CaptureResult> {
    captures.iter().filter(|capture| !capture.by_hook).cloned().collect()
}
