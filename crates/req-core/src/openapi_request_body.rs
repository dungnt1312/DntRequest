//! The body of an OpenAPI operation, with a sample made from its schema.

use crate::openapi_document::SpecDocument;
use crate::openapi_parameters::{parameter_row, parameter_value};
use crate::openapi_schema_example::{name_credentials, sample};
use crate::request_model::{KeyValue, MultipartPart, RequestBody};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const FORM: &str = "application/x-www-form-urlencoded";
const MULTIPART: &str = "multipart/form-data";

pub(crate) struct BodyReader<'a> {
    pub spec: &'a SpecDocument,
    pub secrets: &'a mut BTreeSet<String>,
    pub notes: &'a mut Vec<String>,
}

fn is_file(schema: &Value) -> bool {
    schema["type"] == "file" || schema["format"] == "binary" || schema["contentMediaType"].is_string()
}

fn text(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), String::from)
}

impl BodyReader<'_> {
    fn sampled(&mut self, media: &Value) -> Option<Value> {
        let named = media["examples"].as_object().and_then(|all| all.values().next()).and_then(|first| self.spec.resolve(first)).map(|first| &first["value"]);
        let own = [Some(&media["example"]), named].into_iter().flatten().find(|v| !v.is_null()).cloned();
        let mut value = own.or_else(|| sample(self.spec, &media["schema"]))?;
        name_credentials(&mut value, self.secrets);
        Some(value)
    }

    fn fields(&mut self, media: &Value) -> Vec<(String, Value, bool)> {
        let schema = self.spec.resolve(&media["schema"]).unwrap_or(&Value::Null);
        let value = self.sampled(media).unwrap_or_default();
        let file = |name: &str| self.spec.resolve(&schema["properties"][name]).is_some_and(|field| is_file(field) || self.spec.resolve(&field["items"]).is_some_and(is_file));
        value.as_object().into_iter().flatten().map(|(name, value)| (name.clone(), value.clone(), file(name))).collect()
    }

    fn of_media(&mut self, content_type: &str, media: &Value, owner: &str) -> RequestBody {
        let kind = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        if kind == FORM {
            return RequestBody::Form { fields: self.fields(media).into_iter().map(|(name, value, _)| KeyValue::new(name, text(&value))).collect() };
        }
        if kind == MULTIPART {
            let part = |(name, value, is_file): (String, Value, bool)| if is_file { MultipartPart::file(name, "") } else { MultipartPart::text(name, text(&value)) };
            return RequestBody::Multipart { parts: self.fields(media).into_iter().map(part).collect() };
        }
        if kind.contains("json") || kind == "*/*" {
            let value = self.sampled(media).unwrap_or_else(|| json!({}));
            let content_type = if kind == "*/*" { "application/json" } else { content_type };
            return RequestBody::Raw { content_type: content_type.to_string(), text: serde_json::to_string_pretty(&value).unwrap_or_default() };
        }
        let example = [&media["example"], &media["schema"]["example"]].into_iter().find_map(Value::as_str);
        if let Some(example) = example {
            return RequestBody::Raw { content_type: content_type.to_string(), text: example.to_string() };
        }
        if kind.starts_with("text/") || kind.contains("xml") {
            self.notes.push(format!("{owner}: no sample body for {content_type}"));
            return RequestBody::Raw { content_type: content_type.to_string(), text: String::new() };
        }
        RequestBody::Binary { path: String::new(), content_type: content_type.to_string() }
    }

    /// OpenAPI 3: JSON when it is offered, else the first kind.
    pub fn of_request_body(&mut self, body: &Value, owner: &str) -> RequestBody {
        let content = self.spec.resolve(body).and_then(|body| body["content"].as_object());
        let Some(content) = content.filter(|c| !c.is_empty()) else { return RequestBody::None };
        let json = content.iter().find(|(kind, _)| kind.to_ascii_lowercase().contains("json"));
        let Some((kind, media)) = json.or_else(|| content.iter().next()) else { return RequestBody::None };
        self.of_media(kind, media, owner)
    }

    /// Swagger 2.0: a `body` parameter or `formData` ones.
    pub fn of_swagger(&mut self, parameters: &[&Value], consumes: &Value, owner: &str) -> RequestBody {
        let kinds: Vec<&str> = consumes.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if let Some(body) = parameters.iter().find(|p| p["in"] == "body") {
            let kind = kinds.iter().find(|k| k.contains("json")).or(kinds.first()).copied().unwrap_or("application/json");
            return self.of_media(kind, body, owner);
        }
        let fields: Vec<&&Value> = parameters.iter().filter(|p| p["in"] == "formData").collect();
        if fields.is_empty() {
            return RequestBody::None;
        }
        if kinds.contains(&MULTIPART) || fields.iter().any(|p| p["type"] == "file") {
            let parts = fields.into_iter().map(|field| {
                let row = parameter_row(self.spec, field, self.secrets);
                let part = if field["type"] == "file" { MultipartPart::file(row.key, "") } else { MultipartPart::text(row.key, row.value) };
                MultipartPart { enabled: row.enabled, description: row.description, ..part }
            });
            return RequestBody::Multipart { parts: parts.collect() };
        }
        RequestBody::Form { fields: fields.into_iter().map(|field| parameter_row(self.spec, field, self.secrets)).collect() }
    }
}

/// The variable of a path parameter and its sample.
pub(crate) fn path_variable(spec: &SpecDocument, parameter: &Value) -> KeyValue {
    KeyValue::new(parameter["name"].as_str().unwrap_or_default(), parameter_value(spec, parameter))
}
