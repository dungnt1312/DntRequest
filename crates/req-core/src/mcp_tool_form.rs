//! The "Try tool" form: fields read from a tool's input schema, and the arguments object built
//! from what was typed. Anything the fields cannot express goes through the raw JSON mode.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Text,
    Number,
    Integer,
    Boolean,
    Choice(Vec<String>),
    /// Objects, arrays and unusual schemas: typed as JSON.
    Json,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormField {
    pub name: String,
    pub description: String,
    pub required: bool,
    pub kind: FieldKind,
}

impl FormField {
    /// Short type word shown next to the name.
    pub fn type_label(&self) -> &'static str {
        match self.kind {
            FieldKind::Text => "string",
            FieldKind::Number => "number",
            FieldKind::Integer => "integer",
            FieldKind::Boolean => "boolean",
            FieldKind::Choice(_) => "choice",
            FieldKind::Json => "JSON",
        }
    }
}

/// Required fields first, otherwise in the schema's order.
pub fn form_fields(schema: &Value) -> Vec<FormField> {
    let required: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut fields: Vec<FormField> = schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, property)| {
            let choices: Vec<String> = property["enum"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
            let kind = match property["type"].as_str() {
                _ if !choices.is_empty() => FieldKind::Choice(choices),
                Some("string") => FieldKind::Text,
                Some("number") => FieldKind::Number,
                Some("integer") => FieldKind::Integer,
                Some("boolean") => FieldKind::Boolean,
                _ => FieldKind::Json,
            };
            FormField {
                name: name.clone(),
                description: property["description"].as_str().unwrap_or_default().to_string(),
                required: required.contains(&name.as_str()),
                kind,
            }
        })
        .collect();
    fields.sort_by_key(|f| !f.required);
    fields
}

fn typed(field: &FormField, text: &str) -> Result<Value> {
    let name = &field.name;
    Ok(match &field.kind {
        FieldKind::Text | FieldKind::Choice(_) => Value::String(text.to_string()),
        FieldKind::Integer => Value::from(text.trim().parse::<i64>().map_err(|_| anyhow!("\"{name}\" must be a whole number"))?),
        FieldKind::Number => serde_json::from_str::<Value>(text.trim()).ok().filter(Value::is_number).ok_or_else(|| anyhow!("\"{name}\" must be a number"))?,
        FieldKind::Boolean => match text.trim() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => bail!("\"{name}\" must be true or false"),
        },
        FieldKind::Json => serde_json::from_str(text.trim()).map_err(|e| anyhow!("\"{name}\" is not valid JSON: {e}"))?,
    })
}

/// `values[i]` is what was typed for `fields[i]`; an empty optional field is left out.
pub fn form_arguments(fields: &[FormField], values: &[String]) -> Result<Value> {
    let mut out = Map::new();
    for (field, text) in fields.iter().zip(values) {
        if text.trim().is_empty() {
            if field.required && field.kind != FieldKind::Text {
                bail!("\"{}\" is required", field.name);
            }
            if !field.required {
                continue;
            }
        }
        out.insert(field.name.clone(), typed(field, text)?);
    }
    Ok(Value::Object(out))
}
