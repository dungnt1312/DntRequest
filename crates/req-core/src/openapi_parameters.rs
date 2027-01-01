//! Parameters of an OpenAPI operation: query and header rows, `{id}` of the path as `{{id}}` with a
//! sample value, form fields of Swagger 2.0.

use crate::imported_request_literals::{is_credential_name, variable_name};
use crate::openapi_document::SpecDocument;
use crate::openapi_schema_example::sample;
use crate::request_model::KeyValue;
use serde_json::Value;
use std::collections::BTreeSet;

/// The parameters of the path, overridden by those of the operation.
pub(crate) fn parameters<'a>(spec: &'a SpecDocument, path_item: &'a Value, operation: &'a Value) -> Vec<&'a Value> {
    let mut all: Vec<&Value> = Vec::new();
    for list in [&path_item["parameters"], &operation["parameters"]] {
        for parameter in list.as_array().into_iter().flatten().filter_map(|p| spec.resolve(p)) {
            all.retain(|known| (&known["name"], &known["in"]) != (&parameter["name"], &parameter["in"]));
            all.push(parameter);
        }
    }
    all
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        Value::Array(items) => items.iter().map(plain).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// The sample of one parameter as text.
pub(crate) fn parameter_value(spec: &SpecDocument, parameter: &Value) -> String {
    let named = parameter["examples"].as_object().and_then(|all| all.values().next()).and_then(|first| spec.resolve(first)).map(|first| &first["value"]);
    let own = [Some(&parameter["example"]), named, Some(&parameter["x-example"])].into_iter().flatten().find(|v| !v.is_null());
    if let Some(own) = own {
        return plain(own);
    }
    // Swagger 2.0 writes the type into the parameter itself.
    let schema = if parameter["schema"].is_object() { &parameter["schema"] } else { parameter };
    sample(spec, schema).map(|value| plain(&value)).unwrap_or_default()
}

/// One table row. A credential becomes a secret variable without a value.
pub(crate) fn parameter_row(spec: &SpecDocument, parameter: &Value, secrets: &mut BTreeSet<String>) -> KeyValue {
    let name = parameter["name"].as_str().unwrap_or_default();
    let value = if is_credential_name(name) {
        let variable = variable_name(name);
        let text = format!("{{{{{variable}}}}}");
        secrets.insert(variable);
        text
    } else {
        parameter_value(spec, parameter)
    };
    // Optional ones are offered, not sent.
    KeyValue { enabled: parameter["required"] == true, description: one_line(parameter["description"].as_str().unwrap_or_default()), ..KeyValue::new(name, value) }
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(200) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// `/pets/{petId}` as `/pets/{{petId}}`.
pub(crate) fn path_with_variables(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    let mut rest = path;
    while let Some((before, name, after)) = rest.split_once('{').and_then(|(before, tail)| tail.split_once('}').map(|(name, after)| (before, name, after))) {
        out.push_str(&format!("{before}{{{{{name}}}}}"));
        rest = after;
    }
    out.push_str(rest);
    out
}
