//! Which file a command secret starts, and whether the files of the project it runs are still the ones the user
//! saved it with. Names are looked up in PATH only, never in the project or the folder the app runs in: a file that
//! came with a git pull must not become the program.

use crate::command_secret::{CommandError, CommandSecret};
use crate::command_secret_folder::{lookup_folder, named_folder};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What Windows can start directly, in the order a name without an extension is tried.
const EXTENSIONS: [&str; 3] = ["exe", "cmd", "bat"];

/// Programs that run a script and load more files from beside it, without the digits of a version at the end.
const INTERPRETERS: [&str; 20] =
    ["bash", "bun", "cmd", "cscript", "deno", "java", "lua", "node", "perl", "php", "powershell", "pwsh", "py", "python", "pythonw", "pyw", "ruby", "sh", "uv", "wscript"];

impl CommandSecret {
    /// Whether it is an interpreter with a file of the project: that file is pinned, those beside it are not.
    pub fn interprets_project_file(&self) -> bool {
        let program = Path::new(&self.resolved);
        let name = program.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        let is_interpreter = INTERPRETERS.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.'));
        is_interpreter && self.pinned.keys().any(|file| Path::new(file) != real(program))
    }
}

/// Without its symbolic links, to compare places. What cannot be resolved stays as it is.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_program(path: &Path) -> bool {
    path.extension().is_some_and(|ext| EXTENSIONS.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

/// Also the app aliases of the Microsoft Store, which cannot be followed.
fn is_file(path: &Path) -> bool {
    path.is_file() || std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

/// `path` itself, or with one of the extensions when it has none that can be started.
fn with_extension(path: &Path) -> Option<PathBuf> {
    if is_program(path) {
        return Some(path.to_path_buf()).filter(|path| is_file(path));
    }
    let named = |ext: &str| PathBuf::from(format!("{}.{ext}", path.display()));
    EXTENSIONS.into_iter().map(named).find(|path| is_file(path))
}

/// The file to start for `program`; `path_variable` is PATH.
pub(crate) fn find_program(program: &str, project: &Path, path_variable: &std::ffi::OsStr) -> Result<PathBuf> {
    let program = program.trim();
    let given = Path::new(program);
    if given.is_absolute() {
        let found = with_extension(given);
        if found.is_none() && is_file(given) {
            bail!("Windows cannot start {program} by itself: enter the program that runs it, and the file as an argument");
        }
        return found.with_context(|| format!("there is no program {program}"));
    }
    ensure!(!program.contains(['\\', '/', ':']), "write the whole path of the program, or only its name");
    let project = real(project);
    // An empty or relative entry means "where the app happens to run".
    let folders = std::env::split_paths(path_variable).filter(|folder| folder.is_absolute());
    let outside = |path: &PathBuf| !real(path).starts_with(&project);
    let found = folders.filter(outside).filter_map(|folder| with_extension(&folder.join(program))).find(outside);
    found.with_context(|| format!("there is no program {program}.exe, .cmd or .bat in PATH"))
}

fn hash(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hash)?;
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The files inside the project that `command` names, as its program or in an argument (`script.py`, `--file=script.py`).
fn project_files(command: &CommandSecret, project: &Path, folder: &Path) -> std::io::Result<BTreeMap<String, String>> {
    let project = real(project);
    let after_equals = command.arguments.iter().filter_map(|argument| argument.split_once('=').map(|(_, rest)| rest));
    let named = command.arguments.iter().map(String::as_str).chain(after_equals).filter(|text| !text.trim().is_empty()).map(|text| folder.join(text));
    let mut found = BTreeMap::new();
    for path in named.chain([PathBuf::from(&command.resolved)]).filter(|path| path.is_file()) {
        let path = real(&path);
        if path.starts_with(&project) {
            found.insert(path.to_string_lossy().into_owned(), hash(&path)?);
        }
    }
    Ok(found)
}

/// `command` as the user typed it, checked, with its program found and its files pinned: ready to run and to save.
pub fn prepare_command(command: CommandSecret, ws: &Workspace) -> Result<CommandSecret> {
    prepare_with_path(command, ws, &std::env::var_os("PATH").unwrap_or_default())
}

pub fn prepare_with_path(mut command: CommandSecret, ws: &Workspace, path_variable: &std::ffi::OsStr) -> Result<CommandSecret> {
    command.check()?;
    if let Some(folder) = named_folder(&command) {
        ensure!(folder.is_absolute(), "write the whole path of the working folder");
        ensure!(folder.is_dir(), "there is no working folder {}", folder.display());
    }
    command.resolved = find_program(&command.program, ws.root(), path_variable)?.to_string_lossy().into_owned();
    command.pinned = project_files(&command, ws.root(), &lookup_folder(&command, ws)).context("couldn't read the script")?;
    Ok(command)
}

/// Right before a run. A file of the project the command names and that was not there when it was saved counts too.
pub(crate) fn ensure_unchanged(command: &CommandSecret, ws: &Workspace) -> Result<(), CommandError> {
    // Restored from a backup and not saved by the user since (`command_secret_store::put_unconfirmed`).
    if command.resolved.is_empty() {
        return Err(CommandError::NotSet);
    }
    if named_folder(command).is_some_and(|folder| !folder.is_dir()) || !is_file(Path::new(&command.resolved)) {
        return Err(CommandError::NotFound);
    }
    match project_files(command, ws.root(), &lookup_folder(command, ws)) {
        Ok(now) if now == command.pinned => Ok(()),
        _ => Err(CommandError::Changed),
    }
}
