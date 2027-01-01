//! A Bruno collection folder: `bruno.json`, one `.bru` file per request, `folder.bru` /
//! `collection.bru` for what they share, `environments/*.bru`. Scripts and tests are left out.

use crate::bruno_file_blocks::{Block, blocks};
use crate::environment_store::EnvVar;
use crate::folder_settings::FolderSettings;
use crate::imported_collection::{ImportedCollection, ImportedItem};
use crate::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use crate::url_query_codec::split_url_query;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::path::Path;

const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;
const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 30;
const METHODS: [&str; 9] = ["get", "post", "put", "patch", "delete", "head", "options", "trace", "connect"];

pub(crate) fn is_bruno_folder(dir: &Path) -> bool {
    dir.join("bruno.json").is_file()
}

struct Reader {
    files: usize,
    bytes: u64,
    skipped: Vec<String>,
}

fn find<'a>(blocks: &'a [Block], name: &str) -> Option<&'a Block> {
    blocks.iter().find(|block| block.name == name)
}

fn rows(block: Option<&Block>) -> Vec<KeyValue> {
    block.into_iter().flat_map(Block::rows).map(|(key, value, enabled)| KeyValue { enabled, ..KeyValue::new(key, value) }).collect()
}

/// Bruno's names for the vault's sake: a secret one is listed without a value.
fn environment(text: &str) -> Vec<EnvVar> {
    let blocks = blocks(text);
    let mut out: Vec<EnvVar> = find(&blocks, "vars").into_iter().flat_map(Block::rows).map(|(key, value, enabled)| EnvVar { enabled, ..EnvVar::new(key, value) }).collect();
    out.extend(find(&blocks, "vars:secret").into_iter().flat_map(Block::names).map(|name| EnvVar::new(name, "")));
    out
}

impl Reader {
    fn read(&mut self, file: &Path) -> Result<String> {
        self.files += 1;
        ensure!(self.files <= MAX_FILES, "the folder holds more than {MAX_FILES} files");
        let size = std::fs::metadata(file).with_context(|| format!("couldn't read {}", file.display()))?.len();
        ensure!(size <= MAX_FILE_BYTES, "{} is too large", file.display());
        self.bytes += size;
        ensure!(self.bytes <= MAX_TOTAL_BYTES, "the folder holds more than {} MB", MAX_TOTAL_BYTES / (1024 * 1024));
        std::fs::read_to_string(file).with_context(|| format!("couldn't read {}", file.display()))
    }

    fn auth(&mut self, blocks: &[Block], mode: &str, owner: &str) -> AuthConfig {
        let block = find(blocks, &format!("auth:{mode}"));
        let get = |key: &str| block.map(|b| b.get(key)).unwrap_or_default();
        match mode {
            "inherit" => AuthConfig::Inherit,
            "" | "none" => AuthConfig::None,
            "bearer" => AuthConfig::Bearer { token: get("token") },
            "basic" => AuthConfig::Basic { username: get("username"), password: get("password") },
            "apikey" => AuthConfig::ApiKey { key: get("key"), value: get("value"), in_query: get("placement").contains("query") },
            "oauth2" => {
                self.skipped.push(format!("{owner}: oauth2 is kept as the kind of auth; set up the sign-in in the Auth section"));
                AuthConfig::Oauth2
            }
            other => {
                self.skipped.push(format!("{owner}: auth type {other} is not supported"));
                AuthConfig::None
            }
        }
    }

    fn body(&mut self, blocks: &[Block], mode: &str, owner: &str) -> RequestBody {
        let text = |name: &str| find(blocks, name).map(|b| b.text.clone()).unwrap_or_default();
        let raw = |content_type: &str, text: String| RequestBody::Raw { content_type: content_type.into(), text };
        match mode {
            "" | "none" => RequestBody::None,
            "json" => raw("application/json", find(blocks, "body:json").or_else(|| find(blocks, "body")).map(|b| b.text.clone()).unwrap_or_default()),
            "text" => raw("text/plain", text("body:text")),
            "xml" => raw("application/xml", text("body:xml")),
            "formUrlEncoded" | "form-urlencoded" => RequestBody::Form { fields: rows(find(blocks, "body:form-urlencoded")) },
            "multipartForm" | "multipart-form" => {
                let parts: Vec<MultipartPart> = rows(find(blocks, "body:multipart-form"))
                    .into_iter()
                    .map(|row| {
                        let part = if row.value.starts_with("@file(") { MultipartPart::file(row.key, "") } else { MultipartPart::text(row.key, row.value) };
                        MultipartPart { enabled: row.enabled, ..part }
                    })
                    .collect();
                if parts.iter().any(|p| p.kind == crate::request_model::PartKind::File) {
                    self.skipped.push(format!("{owner}: choose the files of the body again"));
                }
                RequestBody::Multipart { parts }
            }
            "graphql" => RequestBody::Graphql { query: text("body:graphql"), variables: text("body:graphql:vars"), operation_name: String::new() },
            other => {
                self.skipped.push(format!("{owner}: body type {other} is not supported"));
                RequestBody::None
            }
        }
    }

    fn note_scripts(&mut self, blocks: &[Block], owner: &str) {
        let has = |start: &str| blocks.iter().any(|b| b.name.starts_with(start) && !b.text.trim().is_empty());
        for (start, what) in [("script", "scripts"), ("tests", "tests"), ("assert", "assertions"), ("vars:post-response", "variables taken from the response")] {
            if has(start) {
                self.skipped.push(format!("{owner}: its {what} were left out"));
            }
        }
    }

    fn request(&mut self, text: &str, owner: &str) -> Option<RequestDoc> {
        let blocks = blocks(text);
        let (method, line) = METHODS.iter().find_map(|method| Some((*method, find(&blocks, method)?)))?;
        let (url, typed) = split_url_query(&line.get("url"));
        let listed = find(&blocks, "params:query").or_else(|| find(&blocks, "query"));
        self.note_scripts(&blocks, owner);
        let mut url = url;
        for (key, value, _) in find(&blocks, "params:path").into_iter().flat_map(Block::rows) {
            url = url.split('/').map(|part| if part == format!(":{key}") { value.as_str() } else { part }).collect::<Vec<_>>().join("/");
        }
        Some(RequestDoc {
            method: method.to_ascii_uppercase(),
            url,
            params: if listed.is_some() { rows(listed) } else { typed },
            headers: rows(find(&blocks, "headers")),
            body: self.body(&blocks, &line.get("body"), owner),
            auth: self.auth(&blocks, &line.get("auth"), owner),
            docs: find(&blocks, "docs").map(|b| b.text.trim().to_string()).unwrap_or_default(),
            ..Default::default()
        })
    }

    fn shared(&mut self, text: &str, owner: &str) -> FolderSettings {
        let blocks = blocks(text);
        self.note_scripts(&blocks, owner);
        let mode = find(&blocks, "auth").map_or("inherit".into(), |b| b.get("mode"));
        FolderSettings { auth: self.auth(&blocks, &mode, owner), headers: rows(find(&blocks, "headers")), variables: rows(find(&blocks, "vars:pre-request")), ..Default::default() }
    }

    /// Links are not followed: the walk stays inside the chosen folder.
    fn items(&mut self, dir: &Path, depth: usize) -> Result<Vec<(i64, ImportedItem)>> {
        ensure!(depth <= MAX_DEPTH, "the folder is nested too deeply");
        let mut out = Vec::new();
        let mut entries: Vec<_> = std::fs::read_dir(dir).with_context(|| format!("couldn't read {}", dir.display()))?.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let (kind, name) = (entry.file_type()?, entry.file_name().to_string_lossy().into_owned());
            if kind.is_dir() {
                if name.starts_with('.') || name == "node_modules" || (depth == 0 && name == "environments") {
                    continue;
                }
                let folder_file = entry.path().join("folder.bru");
                let settings = if folder_file.is_file() { self.read(&folder_file).map(|text| self.shared(&text, &name))? } else { FolderSettings::default() };
                let items = self.sorted(&entry.path(), depth + 1)?;
                if !items.is_empty() {
                    out.push((i64::MAX, ImportedItem::Folder { name, settings, items }));
                }
            } else if let Some(stem) = name.strip_suffix(".bru").filter(|stem| kind.is_file() && !matches!(*stem, "folder" | "collection")) {
                let text = self.read(&entry.path())?;
                let order = blocks(&text).iter().find(|b| b.name == "meta").and_then(|b| b.get("seq").parse().ok()).unwrap_or(i64::MAX);
                match self.request(&text, stem) {
                    Some(doc) => out.push((order, ImportedItem::Request { name: stem.to_string(), doc: Box::new(doc) })),
                    None => self.skipped.push(format!("{stem}: not an HTTP request")),
                }
            }
        }
        Ok(out)
    }

    fn sorted(&mut self, dir: &Path, depth: usize) -> Result<Vec<ImportedItem>> {
        let mut items = self.items(dir, depth)?;
        items.sort_by_key(|(order, _)| *order);
        Ok(items.into_iter().map(|(_, item)| item).collect())
    }
}

pub(crate) fn read_bruno_folder(dir: &Path) -> Result<ImportedCollection> {
    let mut reader = Reader { files: 0, bytes: 0, skipped: Vec::new() };
    let about: Value = serde_json::from_str(&reader.read(&dir.join("bruno.json"))?).context("bruno.json is not valid JSON")?;
    let collection_file = dir.join("collection.bru");
    let settings = if collection_file.is_file() { reader.read(&collection_file).map(|text| reader.shared(&text, "Collection"))? } else { FolderSettings::default() };
    let items = reader.sorted(dir, 0)?;
    let mut environments = Vec::new();
    for entry in std::fs::read_dir(dir.join("environments")).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(stem) = name.strip_suffix(".bru").filter(|_| entry.file_type().is_ok_and(|kind| kind.is_file())) {
            environments.push((stem.to_string(), environment(&reader.read(&entry.path())?)));
        }
    }
    environments.sort_by(|a, b| a.0.cmp(&b.0));
    let name = about["name"].as_str().map(String::from).or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    Ok(ImportedCollection { name, settings, items, environments, skipped: reader.skipped })
}
