//! Tells what a file chosen for import is, by its content first and its name second.

use crate::bruno_import::{is_bruno_folder, read_bruno_folder};
use crate::har_import::{is_har, read_har};
use crate::http_file_import::{is_http_file, read_http_file};
use crate::import_size_limits::{count_items, count_postman_items};
use crate::imported_collection::{ImportedCollection, write_collection};
use crate::insomnia_import::{is_insomnia, read_insomnia};
use crate::openapi_document::{is_openapi, parse_json_or_yaml};
use crate::openapi_import::{OpenApiFile, from_json};
use crate::postman_collection_import::{ImportSummary, import_postman_v21};
use crate::postman_environment_import::is_postman_environment;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::path::Path;

/// Larger files are not what these formats are for (a HAR with embedded pictures comes closest).
const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

const MAX_HTTP_FILE_BYTES: usize = 20 * 1024 * 1024;

pub enum ImportFile {
    /// Shown as a preview first (`openapi_import::plan_import`).
    OpenApi(OpenApiFile),
    /// Needs a collection to belong to (`postman_environment_import`).
    PostmanEnvironment(Value),
    /// Imported as a new collection by `import_foreign`.
    Collection(ForeignCollection),
}

pub enum ForeignCollection {
    Postman(Value),
    /// Already read: Insomnia, HAR, Bruno, `.http`.
    Read(ReadCollection),
}

pub struct ReadCollection {
    format: &'static str,
    collection: ImportedCollection,
}

impl ForeignCollection {
    pub fn format(&self) -> &'static str {
        match self {
            Self::Postman(_) => "Postman",
            Self::Read(read) => read.format,
        }
    }

    pub(crate) fn read(format: &'static str, collection: ImportedCollection) -> Self {
        Self::Read(ReadCollection { format, collection })
    }

    /// Requests and folders it would make.
    pub(crate) fn count(&self) -> usize {
        match self {
            Self::Postman(json) => count_postman_items(&json["item"]),
            Self::Read(read) => count_items(&read.collection.items),
        }
    }
}

fn read(format: &'static str, collection: ImportedCollection) -> ImportFile {
    ImportFile::Collection(ForeignCollection::read(format, collection))
}

/// `name`: of the file, without its extension.
pub(crate) fn recognise_text(text: &str, name: &str) -> Result<ImportFile> {
    // Before YAML, which takes nearly any text for a string.
    if is_http_file(text) {
        ensure!(text.len() <= MAX_HTTP_FILE_BYTES, "the .http file is larger than {} MB", MAX_HTTP_FILE_BYTES / (1024 * 1024));
        return Ok(read("HTTP file", read_http_file(text, name)?));
    }
    let json = parse_json_or_yaml(text)?;
    if is_openapi(&json) || json["swagger"].is_string() {
        return from_json(json).map(ImportFile::OpenApi);
    }
    if is_postman_environment(&json) {
        return Ok(ImportFile::PostmanEnvironment(json));
    }
    if json["info"]["schema"].is_string() {
        return Ok(ImportFile::Collection(ForeignCollection::Postman(json)));
    }
    if is_insomnia(&json) {
        return Ok(read("Insomnia", read_insomnia(&json)?));
    }
    if is_har(&json) {
        return Ok(read("HAR", read_har(&json)?));
    }
    bail!("the file is none of these: OpenAPI, Postman, Insomnia (v4 JSON), HAR, .http")
}

/// A file, or the folder of a Bruno collection.
pub fn recognise(file: &Path) -> Result<ImportFile> {
    if file.is_dir() {
        ensure!(is_bruno_folder(file), "the folder is not a Bruno collection: it has no bruno.json");
        return Ok(read("Bruno", read_bruno_folder(file)?));
    }
    let name = || format!("couldn't read {}", file.display());
    let size = std::fs::metadata(file).with_context(name)?.len();
    ensure!(size <= MAX_FILE_BYTES, "the file is larger than {} MB", MAX_FILE_BYTES / (1024 * 1024));
    let bytes = std::fs::read(file).with_context(name)?;
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    recognise_text(&String::from_utf8_lossy(&bytes), &stem)
}

pub fn import_foreign(ws: &Workspace, collection: ForeignCollection) -> Result<ImportSummary> {
    match collection {
        ForeignCollection::Postman(json) => import_postman_v21(&json, ws),
        ForeignCollection::Read(read) => write_collection(ws, read.collection),
    }
}
