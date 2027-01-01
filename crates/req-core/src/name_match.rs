//! The one rule for "is this the same collection / environment / panel?". Names are compared
//! exactly as stored on disk except for ASCII letter case, which Windows ignores. Unicode case
//! folding and normalisation are not used: both turn U+212A KELVIN SIGN into `k`, while NTFS
//! keeps the two names apart, so a look-alike folder would pass for the real one. A name that
//! Windows would open but this rule does not match (`\u{c9}` for `\u{e9}`) is "not found".

use std::io::ErrorKind;
use std::path::Path;

/// Key form of a name.
pub fn fold(name: &str) -> String {
    name.to_ascii_lowercase()
}

pub fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The entry of `dir` that `wanted` means, spelled as on disk: an exact match first.
pub(crate) fn on_disk_name(dir: &Path, wanted: &str) -> std::io::Result<Option<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut found = None;
    for entry in entries {
        let Ok(name) = entry?.file_name().into_string() else { continue };
        if name == wanted {
            return Ok(Some(name));
        }
        if same_name(&name, wanted) {
            found = Some(name);
        }
    }
    Ok(found)
}

/// Whether two existing paths are one file or folder (`\u{e9}` and `\u{c9}` on NTFS).
pub(crate) fn same_entry(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Whether `stored`, a key written by a version that lower-cased all of Unicode, stands for `name`.
/// Upper-casing both keeps look-alikes apart: U+212A stays itself, `k` becomes `K`.
pub(crate) fn is_legacy_key(stored: &str, name: &str) -> bool {
    stored == name.to_lowercase() && stored.to_uppercase() == name.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::{is_legacy_key, same_name};

    #[test]
    fn only_ascii_case_is_ignored() {
        assert!(same_name("Stock", "sTOCK"));
        for (a, b) in [("stock", "stoc\u{212a}"), ("\u{e5}", "\u{212b}"), ("\u{e9}", "\u{c9}"), ("\u{e9}", "e\u{301}")] {
            assert!(!same_name(a, b), "{a} {b}");
        }
        assert!(is_legacy_key("\u{e9}tage", "\u{c9}tage"));
        assert!(!is_legacy_key("stock", "stoc\u{212a}") && !is_legacy_key("\u{e5}", "\u{212b}"));
    }
}
