//! An OpenAPI 3.0 / 3.1 or Swagger 2.0 file, JSON or YAML, as one JSON value: reading it, following
//! `$ref`s inside it, its title and servers. Nothing outside the file is ever fetched.

use crate::import_size_limits::{ensure_modest, ensure_shallow};
use anyhow::{Result, anyhow, bail, ensure};
use reqwest::Url;
use serde_json::Value;
use std::cell::{Cell, RefCell};

const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
const MAX_SAMPLE_VALUES: usize = 5_000_000;
/// A `$ref` may point at another `$ref`.
const MAX_REF_HOPS: usize = 16;

pub(crate) struct SpecDocument {
    pub root: Value,
    pub swagger2: bool,
    /// References that lead outside the file, each once.
    pub outside_refs: RefCell<Vec<String>>,
    /// References to a missing part of the file.
    pub missing_refs: Cell<usize>,
    /// What the samples of all operations together may still hold: each could repeat the same large
    /// example.
    pub sample_budget: Cell<usize>,
}

/// JSON, or YAML with its merge keys (`<<`) applied. The error names a position, not content.
pub(crate) fn parse_json_or_yaml(text: &str) -> Result<Value> {
    ensure!(text.len() <= MAX_FILE_BYTES, "the file is larger than {} MB", MAX_FILE_BYTES / (1024 * 1024));
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with(['{', '[']) {
        ensure_modest(&mut serde_json::Deserializer::from_str(text))?;
        if let Ok(value) = serde_json::from_str(text) {
            return Ok(value);
        }
    }
    let place = |e: &serde_yaml_ng::Error| e.location().map_or(String::new(), |at| format!(" at line {}, column {}", at.line(), at.column()));
    ensure_shallow(text)?;
    ensure_modest(serde_yaml_ng::Deserializer::from_str(text))?;
    let mut yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(|e| anyhow!("the file is neither valid JSON nor YAML{}", place(&e)))?;
    yaml.apply_merge().map_err(|_| anyhow!("the YAML file uses `<<` in a way that can't be read"))?;
    serde_json::to_value(yaml).map_err(|_| anyhow!("the YAML file has a key that is not text"))
}

pub(crate) fn is_openapi(json: &Value) -> bool {
    json["paths"].is_object() && (json["openapi"].is_string() || json["swagger"].is_string()) || json["openapi"].as_str().is_some_and(|v| v.starts_with("3."))
}

impl SpecDocument {
    pub fn new(root: Value) -> Result<Self> {
        let version = root["openapi"].as_str().or_else(|| root["swagger"].as_str()).unwrap_or_default().to_string();
        let swagger2 = version.starts_with("2.");
        if !swagger2 && !version.starts_with("3.") {
            bail!("not an OpenAPI 3 or Swagger 2.0 file");
        }
        ensure!(root["paths"].is_object() || root["webhooks"].is_object(), "the file describes no paths");
        Ok(Self { root, swagger2, outside_refs: RefCell::default(), missing_refs: Cell::default(), sample_budget: Cell::new(MAX_SAMPLE_VALUES) })
    }

    pub fn title(&self) -> String {
        self.root["info"]["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("API").to_string()
    }

    /// `value`, or what its `$ref` points to; `None` when that cannot be found in the file.
    pub fn resolve<'a>(&'a self, mut value: &'a Value) -> Option<&'a Value> {
        for _ in 0..MAX_REF_HOPS {
            let Some(target) = value["$ref"].as_str() else { return Some(value) };
            let Some(pointer) = target.strip_prefix('#') else {
                let mut outside = self.outside_refs.borrow_mut();
                if !outside.iter().any(|known| known == target) {
                    outside.push(target.to_string());
                }
                return None;
            };
            // The fragment is percent-encoded, the pointer's own `~1` is undone by `pointer`.
            let pointer = crate::url_query_codec::decode_component(&pointer.replace('+', "%2B")).unwrap_or_default();
            let Some(found) = self.root.pointer(&pointer) else {
                self.missing_refs.set(self.missing_refs.get() + 1);
                return None;
            };
            value = found;
        }
        None
    }

    fn server_urls(&self) -> Vec<(String, String)> {
        if self.swagger2 {
            let base = self.root["basePath"].as_str().unwrap_or_default();
            let Some(host) = self.root["host"].as_str().filter(|h| !h.is_empty()) else { return vec![(String::new(), base.to_string())] };
            let schemes: Vec<&str> = self.root["schemes"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| matches!(*s, "http" | "https")).collect();
            let scheme = if schemes.is_empty() || schemes.contains(&"https") { "https" } else { "http" };
            return vec![(String::new(), format!("{scheme}://{host}{base}"))];
        }
        let filled = |server: &Value| {
            let mut url = server["url"].as_str().unwrap_or_default().to_string();
            for (name, variable) in server["variables"].as_object().into_iter().flatten() {
                url = url.replace(&format!("{{{name}}}"), variable["default"].as_str().unwrap_or_default());
            }
            (server["description"].as_str().unwrap_or_default().trim().to_string(), url)
        };
        self.root["servers"].as_array().into_iter().flatten().map(filled).filter(|(_, url)| !url.is_empty()).collect()
    }

    /// (environment name, base URL) for each server; never empty. Names are unique.
    pub fn servers(&self, notes: &mut Vec<String>) -> Vec<(String, String)> {
        let mut servers: Vec<(String, String)> = Vec::new();
        for (description, url) in self.server_urls() {
            let url = url.trim_end_matches('/').to_string();
            let Some(mut parsed) = Url::parse(&url).ok().filter(|u| u.has_host() && matches!(u.scheme(), "http" | "https")) else {
                notes.push(format!("The server \"{url}\" has no host: write the full address into base_url"));
                servers.push((description, format!("http://localhost{}{url}", if url.is_empty() || url.starts_with('/') { "" } else { "/" })));
                continue;
            };
            let url = if parsed.username().is_empty() && parsed.password().is_none() {
                url
            } else {
                notes.push("A server address held a user name and password; they were left out".into());
                let _ = parsed.set_username("");
                let _ = parsed.set_password(None);
                parsed.as_str().trim_end_matches('/').to_string()
            };
            let name = if description.is_empty() || description.chars().count() > 40 { parsed.host_str().unwrap_or("server").to_string() } else { description };
            servers.push((name, url));
        }
        if servers.is_empty() {
            notes.push("The file names no server: write the address into base_url".into());
            servers.push(("default".into(), "http://localhost".into()));
        }
        for at in 0..servers.len() {
            let base = crate::postman_collection_import::safe_name(&servers[at].0, "default");
            let mut name = base.clone();
            let mut number = 1;
            while servers[..at].iter().any(|(known, _)| crate::name_match::same_name(known, &name)) {
                number += 1;
                name = format!("{base} ({number})");
            }
            servers[at].0 = name;
        }
        servers
    }
}
