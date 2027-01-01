//! A damaged file of the data folder is kept beside the new one as `<name>.damaged-<time>.<extension>`, so that somebody
//! can still look into it. Only the newest three per file, and none for longer than 30 days: it may hold an old token.

use crate::app_paths::{now_ms, write_file_atomic};
use std::path::{Path, PathBuf};

const KEPT: usize = 3;
const KEPT_FOR_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const MARK: &str = ".damaged-";

/// The name in front of the mark, and when it was kept.
fn parts_of(path: &Path) -> Option<(&str, u64)> {
    let (name, rest) = path.file_name()?.to_str()?.split_once(MARK)?;
    Some((name, rest.split_once('.')?.0.parse().ok()?))
}

/// Oldest first.
fn kept_in(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut kept: Vec<_> = entries.map(|entry| entry.path()).filter(|path| parts_of(path).is_some()).collect();
    kept.sort_by_key(|path| parts_of(path).map(|(_, at)| at));
    kept
}

/// `bytes`: what `file` holds. The same content is kept once.
pub(crate) fn keep_damaged(file: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let text = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (name, extension) = (text(file.file_stem()), text(file.extension()));
    let mut kept = kept_in(file.parent().unwrap_or(Path::new("")));
    kept.retain(|path| parts_of(path).is_some_and(|(of, _)| of == name));
    if let Some(same) = kept.iter().find(|path| std::fs::read(path).is_ok_and(|old| old == bytes)) {
        return Ok(same.clone());
    }
    let place = file.with_file_name(format!("{name}{MARK}{}.{extension}", now_ms()));
    write_file_atomic(&place, bytes)?;
    kept.push(place.clone());
    for old in &kept[..kept.len().saturating_sub(KEPT)] {
        let _ = std::fs::remove_file(old);
    }
    Ok(place)
}

/// Call at start.
pub fn remove_old_damaged_files(data_dir: &Path) {
    let oldest = now_ms().saturating_sub(KEPT_FOR_MS);
    for folder in [data_dir.to_path_buf(), data_dir.join("vault")] {
        for file in kept_in(&folder).iter().filter(|path| parts_of(path).is_some_and(|(_, at)| at < oldest)) {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{KEPT_FOR_MS, remove_old_damaged_files};
    use crate::app_paths::now_ms;

    #[test]
    fn only_damaged_files_of_more_than_30_days_go() {
        let dir = std::env::temp_dir().join(format!("req-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let (old, new) = (now_ms() - KEPT_FOR_MS - 60_000, now_ms() - KEPT_FOR_MS + 60_000);
        let gone = [format!("ui-prefs.damaged-{old}.json"), format!("vault/approvals-inbox.damaged-{old}.dat")];
        let stays = [format!("ui-prefs.damaged-{new}.json"), "ui-prefs.json".into(), "ui-prefs.last-good.json".into(), "my.damaged-notes.json".into(), "vault/a.vault".into()];
        gone.iter().chain(&stays).for_each(|name| std::fs::write(dir.join(name), "x").unwrap());
        remove_old_damaged_files(&dir);
        assert!(gone.iter().all(|name| !dir.join(name).exists()) && stays.iter().all(|name| dir.join(name).exists()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
