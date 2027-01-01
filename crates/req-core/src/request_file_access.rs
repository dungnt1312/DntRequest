//! Which files a request body may send. A path is relative to the workspace folder; an absolute
//! one is accepted only when the user picked that file in the app, which is remembered in the app
//! data folder, so neither a tool nor a file in the workspace can name another one. Agents only get
//! files of the request's collection, and hidden files are for the user alone.

use crate::app_paths::write_file_atomic;
use crate::caller_policy::Caller;
use crate::collection_settings::SETTINGS_FILE;
use crate::request_payload::{OpenedFile, RequestPayload, SCANNED_FILE_BYTES};
use crate::secret_backup::BACKUP_EXTENSION;
use crate::secret_backup_file::is_backup_file;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

const PICKED_FILE: &str = "picked-files.json";

/// Inside the workspace folder by its spelling: only plain names, no `..`, drive or root.
pub(crate) fn is_workspace_relative(path: &str) -> bool {
    !path.trim().is_empty() && !path.contains(':') && Path::new(path).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn key(path: &str) -> String {
    let text = path.replace('/', "\\");
    if cfg!(windows) { text.to_lowercase() } else { path.to_string() }
}

fn picked(ws: &Workspace) -> Vec<String> {
    let text = std::fs::read_to_string(ws.data_dir().join(PICKED_FILE)).unwrap_or_default();
    // A damaged list only means that files have to be picked again.
    serde_json::from_str(&text).unwrap_or_default()
}

/// Called for a file the user chose in a file dialog. Returns what to write into the request: a
/// relative path inside the workspace, else the absolute path, which is then allowed.
pub fn allow_picked_file(ws: &Workspace, file: &Path) -> Result<String> {
    static WRITE: Mutex<()> = Mutex::new(());
    let real = std::fs::canonicalize(file).with_context(|| format!("couldn't open {}", file.display()))?;
    ensure!(real.is_file(), "{} is not a file", file.display());
    let root = std::fs::canonicalize(ws.root()).context("cannot resolve the workspace folder")?;
    if is_hidden(real.strip_prefix(&root).unwrap_or(&real)) || is_hidden(file.strip_prefix(ws.root()).unwrap_or(file)) {
        HIDDEN_PICKED.lock().unwrap_or_else(PoisonError::into_inner).insert(real.clone());
    }
    if let Ok(relative) = real.strip_prefix(&root) {
        return Ok(relative.to_string_lossy().replace('\\', "/"));
    }
    let text = file.to_string_lossy().into_owned();
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut list = picked(ws);
    if !list.contains(&key(&text)) {
        list.push(key(&text));
        std::fs::create_dir_all(ws.data_dir())
            .and_then(|()| write_file_atomic(&ws.data_dir().join(PICKED_FILE), serde_json::to_string_pretty(&list)?.as_bytes()))
            .context("couldn't remember the chosen file")?;
    }
    Ok(text)
}

/// Who sends, and from which collection.
#[derive(Clone, Copy)]
pub(crate) struct FileRights<'a> {
    pub caller: Caller,
    pub collection: Option<&'a Path>,
}

/// Canonical paths of the hidden files picked since the app started. Not written down: the next
/// session asks again, and a saved request that names such a file is not enough.
static HIDDEN_PICKED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// `.env`, `.npmrc`, `.ssh/id_rsa`, git's config: a project keeps its own secrets there, and nothing
/// here could tell them from other text.
fn is_hidden(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::Normal(name) if name.to_string_lossy().starts_with('.')))
}

struct Located {
    file: PathBuf,
    outside: bool,
    hidden: bool,
}

/// The file on disk, when the sender may have it.
fn locate(ws: &Workspace, path: &str, rights: FileRights) -> Result<Located> {
    let path = path.trim();
    ensure!(!path.is_empty(), "no file is chosen for the request body");
    if !is_workspace_relative(path) {
        // Checked before the file system is touched: opening an unknown network path would
        // already sign in to that server.
        ensure!(picked(ws).contains(&key(path)), "the file {path} is outside the workspace; choose it with the file button in the app");
        let real = std::fs::canonicalize(path).with_context(|| format!("couldn't open the file {path}"))?;
        let hidden = is_hidden(Path::new(path)) || is_hidden(&real);
        ensure_hidden_allowed(hidden, path, &real, rights)?;
        return Ok(Located { file: PathBuf::from(path), outside: true, hidden });
    }
    let missing = || anyhow!("file not found in the workspace: {path}");
    let real = std::fs::canonicalize(ws.root().join(path)).map_err(|_| missing())?;
    let root = std::fs::canonicalize(ws.root()).context("cannot resolve the workspace folder")?;
    // A link may point anywhere.
    let Ok(inside) = real.strip_prefix(&root) else { bail!("the file {path} leads outside the workspace") };
    let hidden = is_hidden(inside);
    ensure_hidden_allowed(hidden, path, &real, rights)?;
    if rights.caller != Caller::User {
        // A whole project may be the workspace; its other files are none of the agent's business.
        let own = rights.collection.and_then(|folder| std::fs::canonicalize(folder).ok()).is_some_and(|folder| real.starts_with(folder));
        ensure!(own, "agents, schedules and the command line can only send files inside the request's own collection folder: {path}");
    }
    Ok(Located { file: real, outside: false, hidden })
}

fn ensure_hidden_allowed(hidden: bool, path: &str, real: &Path, rights: FileRights) -> Result<()> {
    // It is encrypted, but nobody else has to collect it and try passwords. `real`: Windows opens a name in several spellings.
    let is_backup = real.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(BACKUP_EXTENSION));
    ensure!(rights.caller == Caller::User || !(is_backup || is_backup_file(real)), "a secrets backup can only be sent by the user: {path}");
    if !hidden {
        return Ok(());
    }
    ensure!(rights.caller == Caller::User, "hidden files and folders (names starting with a dot) can only be sent by the user: {path}");
    let picked = HIDDEN_PICKED.lock().unwrap_or_else(PoisonError::into_inner).contains(real);
    ensure!(picked, "hidden files (names starting with a dot) often hold passwords: choose {path} with the file button again to send it. This lasts until the app is closed");
    Ok(())
}

/// The text of a file inside a collection folder, for a tool that reads one: only what an agent may send from there.
pub(crate) fn read_file_of_collection(ws: &Workspace, path: &str, caller: Caller, max_bytes: u64) -> Result<String> {
    let path = path.trim().replace('\\', "/");
    ensure!(is_workspace_relative(&path), "\"file\" must be a path inside the workspace, relative to its folder: {path}");
    let collection = path.split('/').find(|part| !part.is_empty() && *part != ".").unwrap_or_default();
    let folder = ws.root().join(collection);
    // A whole project may be the workspace: a folder of it is a collection once it has settings.
    ensure!(folder.join(SETTINGS_FILE).is_file(), "the file has to be inside the folder of a collection, for example shop/openapi.json: {path}");
    let located = locate(ws, &path, FileRights { caller, collection: Some(&folder) })?;
    ensure!(located.file.is_file(), "not a file: {path}");
    let file = std::fs::File::open(&located.file).with_context(|| format!("couldn't open the file {path}"))?;
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes).with_context(|| format!("couldn't read the file {path}"))?;
    ensure!(bytes.len() as u64 <= max_bytes, "the file {path} is larger than {} MB", max_bytes >> 20);
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What the sender has to know about the files of a body, as written in the request.
#[derive(Default)]
pub(crate) struct OpenedFiles {
    /// The first one that lies outside the workspace.
    pub outside: Option<String>,
    pub hidden: Vec<String>,
}

/// Opens every file of the body.
pub(crate) fn open_files(ws: &Workspace, payload: &mut RequestPayload, rights: FileRights) -> Result<OpenedFiles> {
    let mut opened = OpenedFiles::default();
    for file in payload.files_mut() {
        let Located { file: path, outside, hidden } = locate(ws, &file.path, rights)?;
        let len = match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => bail!("not a file: {}", file.path),
            Err(error) => return Err(error).with_context(|| format!("couldn't open the file {}", file.path)),
        };
        // Small text is held in memory, so what is checked for secrets is what is sent.
        let small = if len <= SCANNED_FILE_BYTES { Some(std::fs::read(&path).with_context(|| format!("couldn't read the file {}", file.path))?) } else { None };
        file.opened = Some(OpenedFile { len: small.as_ref().map_or(len, |bytes| bytes.len() as u64), path, small });
        if outside && opened.outside.is_none() {
            opened.outside = Some(file.path.clone());
        }
        if hidden {
            opened.hidden.push(file.path.clone());
        }
    }
    Ok(opened)
}
