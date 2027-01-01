//! Turns a response body into the points of a dashboard panel. Series mode: `items` picks the
//! records, `x` and `y` are paths inside each record. Stat mode: one `value` path, one point.

use crate::json_path_filter::{JsonPath, parse};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtractRule {
    pub items: Option<String>,
    pub x: Option<String>,
    pub y: Option<String>,
    pub value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: String,
    pub y: f64,
}

/// A path of the rule, kept with its text for error messages.
struct RulePath<'a> {
    field: &'static str,
    text: &'a str,
    path: JsonPath,
}

impl<'a> RulePath<'a> {
    /// `None` when the field is absent or blank.
    fn read(field: &'static str, text: &'a Option<String>) -> Result<Option<Self>> {
        let Some(text) = text.as_deref().filter(|t| !t.trim().is_empty()) else { return Ok(None) };
        let path = parse(text).with_context(|| format!("{field} path `{text}`"))?;
        Ok(Some(Self { field, text, path }))
    }

    fn describe(&self, place: &str) -> String {
        format!("{} path `{}`{place}", self.field, self.text)
    }

    /// The single value the path matches in `root`.
    fn one<'v>(&self, root: &'v Value, place: &str) -> Result<&'v Value> {
        let found = self.path.select(root);
        match found[..] {
            [value] => Ok(value),
            [] => bail!("{} matched nothing", self.describe(place)),
            _ => bail!("{} matched {} values, expected one", self.describe(place), found.len()),
        }
    }

    fn number(&self, root: &Value, place: &str) -> Result<f64> {
        let value = self.one(root, place)?;
        let number = match value {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        };
        number.filter(|n| n.is_finite()).ok_or_else(|| anyhow!("{} is not a number: {}", self.describe(place), preview(value)))
    }

    fn label(&self, root: &Value, place: &str) -> Result<String> {
        match self.one(root, place)? {
            Value::String(s) => Ok(s.clone()),
            value @ (Value::Number(_) | Value::Bool(_)) => Ok(value.to_string()),
            value => bail!("{} is not a text or number: {}", self.describe(place), preview(value)),
        }
    }
}

/// The start of a value, short enough for an error message.
fn preview(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(60) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

pub fn extract(rule: &ExtractRule, body: &Value) -> Result<Vec<Point>> {
    let items = RulePath::read("items", &rule.items)?;
    let x = RulePath::read("x", &rule.x)?;
    let y = RulePath::read("y", &rule.y)?;
    if let Some(value) = RulePath::read("value", &rule.value)? {
        ensure!(items.is_none() && x.is_none() && y.is_none(), "use either `value` or `items` with `x` and `y`, not both");
        return Ok(vec![Point { x: String::new(), y: value.number(body, "")? }]);
    }
    let (Some(items), Some(x), Some(y)) = (items, x, y) else {
        bail!("the extract rule needs `value`, or all of `items`, `x` and `y`");
    };
    let records = items.path.select(body);
    ensure!(!records.is_empty(), "{} matched nothing", items.describe(""));
    records
        .iter()
        .enumerate()
        .map(|(index, record)| {
            let place = format!(" in item {index}");
            Ok(Point { x: x.label(record, &place)?, y: y.number(record, &place)? })
        })
        .collect()
}
