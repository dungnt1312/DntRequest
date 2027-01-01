//! Every operation of an OpenAPI file as a request, plus what the collection shares: servers, auth,
//! sample values of path parameters and names of secrets.

use crate::folder_settings::FolderSettings;
use crate::imported_request_literals::is_credential_name;
use crate::openapi_document::SpecDocument;
use crate::openapi_parameters::{parameter_row, parameters, path_with_variables};
use crate::openapi_request_body::{BodyReader, path_variable};
use crate::openapi_security::Security;
use crate::postman_collection_import::safe_name;
use crate::request_model::{KeyValue, RequestDoc};
use serde_json::Value;
use std::collections::BTreeSet;

const METHODS: [&str; 8] = ["get", "post", "put", "patch", "delete", "head", "options", "trace"];
/// Set by the sender or by the auth, never as a plain header.
const OWN_HEADERS: [&str; 3] = ["accept", "content-type", "authorization"];

pub(crate) struct SpecOperation {
    pub operation_id: Option<String>,
    pub method: String,
    /// As in the file, `/pets/{id}`.
    pub path: String,
    /// The first tag.
    pub folder: Option<String>,
    pub name: String,
    pub doc: RequestDoc,
}

pub(crate) struct SpecContent {
    pub title: String,
    /// (environment, base URL).
    pub servers: Vec<(String, String)>,
    pub shared: FolderSettings,
    pub secrets: BTreeSet<String>,
    pub operations: Vec<SpecOperation>,
    pub notes: Vec<String>,
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value[name].as_str().map(str::trim).filter(|t| !t.is_empty())
}

fn docs_of(operation: &Value) -> String {
    let mut docs = Vec::new();
    if operation["deprecated"] == true {
        docs.push("**Deprecated.**".to_string());
    }
    docs.extend(text(operation, "description").or_else(|| text(operation, "summary")).map(String::from));
    docs.join("\n\n")
}

pub(crate) fn read_operations(spec: &SpecDocument) -> SpecContent {
    let mut notes = Vec::new();
    let servers = spec.servers(&mut notes);
    let mut security = Security::read(spec);
    let mut secrets = BTreeSet::new();
    let mut variables: Vec<KeyValue> = Vec::new();
    let mut operations = Vec::new();
    for (path, item) in spec.root["paths"].as_object().into_iter().flatten().filter(|(path, _)| path.starts_with('/')) {
        let Some(item) = spec.resolve(item) else { continue };
        for method in METHODS {
            let operation = &item[method];
            if !operation.is_object() {
                continue;
            }
            let label = format!("{} {path}", method.to_ascii_uppercase());
            let all = parameters(spec, item, operation);
            let mut doc = RequestDoc { method: method.to_ascii_uppercase(), url: path_with_variables(path), docs: docs_of(operation), auth: security.of_operation(operation), ..Default::default() };
            for parameter in &all {
                match (parameter["in"].as_str(), parameter["name"].as_str()) {
                    (Some("query"), Some(_)) => doc.params.push(parameter_row(spec, parameter, &mut secrets)),
                    (Some("header"), Some(name)) if !OWN_HEADERS.contains(&name.to_ascii_lowercase().as_str()) => doc.headers.push(parameter_row(spec, parameter, &mut secrets)),
                    (Some("path"), Some(name)) if is_credential_name(name) => {
                        secrets.insert(name.trim().to_string());
                    }
                    (Some("path"), Some(name)) if !variables.iter().any(|v| v.key == name) => variables.push(path_variable(spec, parameter)),
                    (Some("cookie"), Some(name)) => notes.push(format!("{label}: the cookie parameter {name} is not set up")),
                    _ => {}
                }
            }
            let mut body = BodyReader { spec, secrets: &mut secrets, notes: &mut notes };
            doc.body = if spec.swagger2 {
                let consumes = if operation["consumes"].is_array() { &operation["consumes"] } else { &spec.root["consumes"] };
                body.of_swagger(&all, consumes, &label)
            } else {
                body.of_request_body(&operation["requestBody"], &label)
            };
            if operation["servers"].is_array() || item["servers"].is_array() {
                notes.push(format!("{label}: has servers of its own; base_url is used"));
            }
            let operation_id = text(operation, "operationId").map(String::from);
            let name = text(operation, "summary").map(String::from).or_else(|| operation_id.clone()).unwrap_or_else(|| label.clone());
            operations.push(SpecOperation {
                folder: operation["tags"][0].as_str().map(|tag| safe_name(tag, "folder")),
                name: safe_name(&name, "request"),
                method: doc.method.clone(),
                path: path.clone(),
                operation_id,
                doc,
            });
        }
    }
    if spec.root["webhooks"].as_object().is_some_and(|w| !w.is_empty()) {
        notes.push("Webhooks are not requests and were skipped".into());
    }
    for outside in spec.outside_refs.borrow().iter() {
        notes.push(format!("A reference outside the file was not followed: {outside}"));
    }
    if spec.missing_refs.get() > 0 {
        notes.push("Some references point to parts the file does not have".into());
    }
    notes.append(&mut security.notes);
    secrets.append(&mut security.secrets);
    // A visible variable of the same name would take the secret's place.
    variables.retain(|v| !secrets.contains(&v.key));
    let shared = FolderSettings { base_url: "{{base_url}}".into(), auth: security.shared, variables, ..Default::default() };
    SpecContent { title: spec.title(), servers, shared, secrets, operations, notes }
}
