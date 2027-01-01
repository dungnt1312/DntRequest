//! A sample value for an OpenAPI schema: its own example or default when it has one, else something
//! of the right type. `$ref`s are followed inside the file; a type that contains itself ends there.

use crate::import_size_limits::weight;
use crate::imported_request_literals::{is_credential_name, variable_name};
use crate::openapi_document::SpecDocument;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const MAX_DEPTH: usize = 12;
/// Schemas may fan out without a cycle; a sample stays readable.
const MAX_VALUES: usize = 2_000;

struct Sampler<'a> {
    spec: &'a SpecDocument,
    /// The `$ref`s being followed right now.
    open: Vec<&'a str>,
    left: usize,
}

fn given(schema: &Value) -> Option<Value> {
    let named = [&schema["example"], &schema["examples"][0], &schema["default"], &schema["const"], &schema["enum"][0]];
    named.into_iter().find(|v| !v.is_null()).cloned()
}

fn type_of(schema: &Value) -> &str {
    let named = match &schema["type"] {
        Value::String(name) => Some(name.as_str()),
        // 3.1: `["string", "null"]`.
        Value::Array(names) => names.iter().filter_map(Value::as_str).find(|name| *name != "null"),
        _ => None,
    };
    named.unwrap_or(if schema["properties"].is_object() || schema["additionalProperties"].is_object() {
        "object"
    } else if schema["items"].is_object() {
        "array"
    } else {
        ""
    })
}

fn text_of(schema: &Value) -> Value {
    json!(match schema["format"].as_str().unwrap_or_default() {
        "date-time" => "2025-01-31T09:30:00Z",
        "date" => "2025-01-31",
        "time" => "09:30:00",
        "uuid" => "3fa85f64-5717-4562-b3fc-2c963f66afa6",
        "email" => "user@example.com",
        "uri" | "url" => "https://example.com",
        "hostname" => "example.com",
        "ipv4" => "192.0.2.1",
        "ipv6" => "2001:db8::1",
        "byte" => "ZXhhbXBsZQ==",
        _ => "string",
    })
}

impl<'a> Sampler<'a> {
    fn sample(&mut self, schema: &'a Value) -> Option<Value> {
        if self.open.len() > MAX_DEPTH || self.left == 0 {
            return None;
        }
        self.left -= 1;
        if let Some(target) = schema["$ref"].as_str() {
            if self.open.contains(&target) {
                return None;
            }
            self.open.push(target);
            let value = self.spec.resolve(schema).and_then(|found| self.sample(found));
            self.open.pop();
            return value;
        }
        if let Some(value) = given(schema) {
            return Some(value);
        }
        // Counts nesting written out in the file as well.
        self.open.push("");
        let value = self.built(schema);
        self.open.pop();
        value
    }

    fn built(&mut self, schema: &'a Value) -> Option<Value> {
        let own = self.object(schema);
        if let Some(parts) = schema["allOf"].as_array() {
            let mut whole = Map::new();
            for part in parts {
                match self.sample(part) {
                    Some(Value::Object(fields)) => whole.extend(fields),
                    Some(value) if parts.len() == 1 && own.is_empty() => return Some(value),
                    _ => {}
                }
            }
            whole.extend(own);
            return Some(Value::Object(whole));
        }
        for choice in ["oneOf", "anyOf"] {
            if let Some(options) = schema[choice].as_array() {
                let first = options.iter().filter(|o| o["type"] != "null").find_map(|option| self.sample(option));
                return match first {
                    Some(Value::Object(mut fields)) => {
                        fields.extend(own);
                        Some(Value::Object(fields))
                    }
                    first => first.or(Some(Value::Object(own))),
                };
            }
        }
        let bound = |name: &str| schema[name].as_f64();
        Some(match type_of(schema) {
            "object" => {
                let mut fields = own;
                if fields.is_empty() && schema["additionalProperties"].is_object() {
                    if let Some(value) = self.sample(&schema["additionalProperties"]) {
                        fields.insert("key".into(), value);
                    }
                }
                Value::Object(fields)
            }
            // An item that cannot be made (a cycle) leaves an empty list, which is valid.
            "array" => Value::Array(self.sample(&schema["items"]).into_iter().collect()),
            "integer" => json!(bound("minimum").map_or(1, |low| low.ceil() as i64)),
            "number" => json!(bound("minimum").unwrap_or(1.5)),
            "boolean" => json!(true),
            "string" => text_of(schema),
            _ => Value::Object(own),
        })
    }

    /// The fields a client sends: what only the server writes is left out.
    fn object(&mut self, schema: &'a Value) -> Map<String, Value> {
        let mut fields = Map::new();
        for (name, field) in schema["properties"].as_object().into_iter().flatten() {
            if field["readOnly"] == true {
                continue;
            }
            // An optional field that contains its own type is left out instead of being null.
            if let Some(value) = self.sample(field) {
                fields.insert(name.clone(), value);
            }
        }
        fields
    }
}

pub(crate) fn sample(spec: &SpecDocument, schema: &Value) -> Option<Value> {
    let budget = spec.sample_budget.get();
    let value = Sampler { spec, open: Vec::new(), left: MAX_VALUES.min(budget) }.sample(schema);
    spec.sample_budget.set(budget.saturating_sub(value.as_ref().map_or(0, weight)));
    value
}

/// `password: "string"` as `password: "{{password}}"`: a sample credential is of no use, and the
/// real one belongs into a secret variable. The names are added to `names`.
pub(crate) fn name_credentials(value: &mut Value, names: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (name, field) in fields {
                if field.is_string() && is_credential_name(name) {
                    let variable = variable_name(name);
                    *field = json!(format!("{{{{{variable}}}}}"));
                    names.insert(variable);
                } else {
                    name_credentials(field, names);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| name_credentials(item, names)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::sample;
    use crate::openapi_document::SpecDocument;
    use serde_json::json;

    #[test]
    fn samples_of_one_file_share_a_budget() {
        let spec = SpecDocument::new(json!({"openapi": "3.0.0", "paths": {}})).unwrap();
        let big = json!({"example": vec![1; 1_000_000]});
        let made = (0..50).filter(|_| sample(&spec, &big).is_some()).count();
        assert!((4..=6).contains(&made), "{made}");
        assert!(sample(&spec, &json!({"type": "string"})).is_none());
    }
}
