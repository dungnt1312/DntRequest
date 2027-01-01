//! `.http` / `.rest` files (VS Code REST Client, JetBrains): requests between `###` lines, `@name =
//! value` variables, `// @name` or `# @name` titles.

use crate::folder_settings::FolderSettings;
use crate::imported_collection::{ImportedCollection, ImportedItem};
use crate::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use crate::url_query_codec::split_url_query;
use anyhow::{Result, ensure};

const METHODS: [&str; 9] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE", "CONNECT"];

fn is_comment(line: &str) -> bool {
    line.starts_with('#') || line.starts_with("//")
}

/// The version may also end the last line of a query that goes over several lines.
fn without_version(line: &str) -> &str {
    line.rsplit_once(' ').filter(|(_, version)| version.starts_with("HTTP/")).map_or(line, |(before, _)| before.trim())
}

/// `POST https://… HTTP/1.1`, or an address alone.
fn request_line(line: &str) -> Option<(String, String)> {
    let line = without_version(line.trim());
    match line.split_once(char::is_whitespace) {
        Some((method, url)) if METHODS.contains(&method.to_ascii_uppercase().as_str()) => Some((method.to_ascii_uppercase(), url.trim().to_string())),
        _ if line.starts_with("http://") || line.starts_with("https://") || line.starts_with("{{") => Some(("GET".into(), line.to_string())),
        _ => None,
    }
}

pub(crate) fn is_http_file(text: &str) -> bool {
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|line| !line.is_empty() && !is_comment(line) && !line.starts_with('@'));
    lines.next().is_some_and(|line| request_line(line).is_some())
}

/// `Basic user password` and `Basic user:password` are written out by REST Client.
fn auth(value: &str) -> Option<AuthConfig> {
    let (scheme, rest) = value.trim().split_once(char::is_whitespace)?;
    let rest = rest.trim();
    if scheme.eq_ignore_ascii_case("bearer") {
        return Some(AuthConfig::Bearer { token: rest.into() });
    }
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let (username, password) = rest.split_once(':').or_else(|| rest.split_once(char::is_whitespace))?;
    Some(AuthConfig::Basic { username: username.trim().into(), password: password.trim().into() })
}

struct Block {
    title: String,
    request: Option<RequestDoc>,
    body: Vec<String>,
    in_body: bool,
    in_script: bool,
}

impl Block {
    fn new(title: &str) -> Self {
        Self { title: title.trim().to_string(), request: None, body: Vec::new(), in_body: false, in_script: false }
    }
}

struct Reader {
    variables: Vec<KeyValue>,
    items: Vec<ImportedItem>,
    skipped: Vec<String>,
    /// `###` with nothing under it is not worth a word.
    block: Block,
}

impl Reader {
    fn note(&mut self, text: &str) {
        let name = if self.block.title.is_empty() { format!("Request {}", self.items.len() + 1) } else { self.block.title.clone() };
        let note = format!("{name}: {text}");
        if !self.skipped.contains(&note) {
            self.skipped.push(note);
        }
    }

    fn finish(&mut self, next_title: &str) {
        let block = std::mem::replace(&mut self.block, Block::new(next_title));
        let Some(mut doc) = block.request else { return };
        let text = block.body.join("\n").trim_end().to_string();
        if !text.is_empty() {
            let header = |name: &str| doc.headers.iter().find(|h| h.key.eq_ignore_ascii_case(name)).map(|h| h.value.clone());
            doc.body = RequestBody::Raw { content_type: header("content-type").unwrap_or_else(|| if text.starts_with(['{', '[']) { "application/json".into() } else { "text/plain".into() }), text };
        }
        if let Some(at) = doc.headers.iter().position(|h| h.key.eq_ignore_ascii_case("authorization"))
            && let Some(auth) = auth(&doc.headers[at].value)
        {
            doc.auth = auth;
            doc.headers.remove(at);
        }
        let path = doc.url.split_once("://").map_or(doc.url.as_str(), |(_, rest)| rest);
        let name = if block.title.is_empty() { format!("{} {}", doc.method, path.split_once('/').map_or(path, |(_, path)| path)) } else { block.title };
        self.items.push(ImportedItem::Request { name, doc: Box::new(doc) });
    }

    fn line(&mut self, line: &str) {
        let trimmed = line.trim();
        if self.block.in_script {
            self.block.in_script = !trimmed.ends_with("%}");
            return;
        }
        if let Some(title) = trimmed.strip_prefix("###") {
            return self.finish(title.trim_start_matches('#'));
        }
        if (trimmed.starts_with("> ") || trimmed.starts_with("< ")) && trimmed.contains("{%") {
            self.block.in_script = !trimmed.ends_with("%}");
            return self.note("its script was left out");
        }
        if self.block.in_body {
            if trimmed.starts_with("< ") || trimmed.starts_with("<@") {
                return self.note("its body comes from a file; choose the file again");
            }
            if trimmed.starts_with("> ") || trimmed.starts_with(">>") {
                return self.note("its response file was left out");
            }
            self.block.body.push(line.trim_end_matches('\r').to_string());
            return;
        }
        if is_comment(trimmed) {
            let text = trimmed.trim_start_matches(['#', '/']).trim();
            if let Some(name) = text.strip_prefix("@name").map(|n| n.trim_start_matches([' ', '=']).trim()).filter(|n| !n.is_empty()) {
                self.block.title = name.to_string();
            } else if text.starts_with('@') {
                self.note(&format!("the setting {} was left out", text.split_whitespace().next().unwrap_or_default()));
            }
            return;
        }
        if self.block.request.is_none() {
            if let Some((name, value)) = trimmed.strip_prefix('@').and_then(|v| v.split_once('=')) {
                self.variables.push(KeyValue::new(name.trim(), value.trim()));
            } else if let Some((method, url)) = request_line(trimmed) {
                self.block.request = Some(RequestDoc { method, url, ..Default::default() });
            } else if !trimmed.is_empty() {
                self.note("a line that is no request was left out");
            }
            return;
        }
        let Some(doc) = &mut self.block.request else { return };
        if trimmed.is_empty() {
            self.block.in_body = true;
        } else if doc.headers.is_empty() && trimmed.starts_with(['?', '&']) {
            doc.url.push_str(without_version(trimmed));
        } else if let Some((name, value)) = trimmed.split_once(':') {
            doc.headers.push(KeyValue::new(name.trim(), value.trim()));
        } else {
            self.note("a line among the headers was left out");
        }
    }
}

pub(crate) fn read_http_file(text: &str, name: &str) -> Result<ImportedCollection> {
    let mut reader = Reader { variables: Vec::new(), items: Vec::new(), skipped: Vec::new(), block: Block::new("") };
    for line in text.trim_start_matches('\u{feff}').lines() {
        reader.line(line);
    }
    reader.finish("");
    ensure!(!reader.items.is_empty(), "the file holds no request");
    for item in &mut reader.items {
        if let ImportedItem::Request { doc, .. } = item {
            (doc.url, doc.params) = split_url_query(&doc.url);
        }
    }
    let settings = FolderSettings { variables: reader.variables, auth: AuthConfig::Inherit, ..Default::default() };
    Ok(ImportedCollection { name: name.to_string(), settings, items: reader.items, skipped: reader.skipped, ..Default::default() })
}
