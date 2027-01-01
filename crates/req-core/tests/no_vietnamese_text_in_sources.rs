//! The app speaks English: no Rust source under `crates/` may contain a Vietnamese letter. Text that
//! must hold one (accent folding, non-ASCII test data) spells it as a `\u{..}` escape.

use std::path::{Path, PathBuf};

/// Lowercase Vietnamese-specific letters; the uppercase forms are derived from them.
const LOWERCASE: &str = concat!(
    "\u{e0}\u{e1}\u{1ea3}\u{e3}\u{1ea1}\u{103}\u{1eb1}\u{1eaf}\u{1eb3}\u{1eb5}\u{1eb7}\u{e2}\u{1ea7}\u{1ea5}\u{1ea9}\u{1eab}\u{1ead}",
    "\u{111}\u{e8}\u{e9}\u{1ebb}\u{1ebd}\u{1eb9}\u{ea}\u{1ec1}\u{1ebf}\u{1ec3}\u{1ec5}\u{1ec7}",
    "\u{ec}\u{ed}\u{1ec9}\u{129}\u{1ecb}",
    "\u{f2}\u{f3}\u{1ecf}\u{f5}\u{1ecd}\u{f4}\u{1ed3}\u{1ed1}\u{1ed5}\u{1ed7}\u{1ed9}\u{1a1}\u{1edd}\u{1edb}\u{1edf}\u{1ee1}\u{1ee3}",
    "\u{f9}\u{fa}\u{1ee7}\u{169}\u{1ee5}\u{1b0}\u{1eeb}\u{1ee9}\u{1eed}\u{1eef}\u{1ef1}",
    "\u{1ef3}\u{fd}\u{1ef7}\u{1ef9}\u{1ef5}",
);

/// Combining tone and vowel marks, which catch decomposed (NFD) text.
const COMBINING: &str = "\u{300}\u{301}\u{302}\u{303}\u{306}\u{309}\u{31b}\u{323}";

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display())) {
        let path = entry.expect("cannot read a directory entry").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn rust_sources_contain_no_vietnamese_text() {
    let forbidden: Vec<char> = LOWERCASE.chars().chain(LOWERCASE.chars().flat_map(char::to_uppercase)).chain(COMBINING.chars()).collect();
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join("crates");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    assert!(!files.is_empty(), "no Rust sources under {}", crates.display());

    let mut hits = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
        for (index, line) in text.lines().enumerate() {
            if line.contains(forbidden.as_slice()) {
                hits.push(format!("{}:{}: {}", file.display(), index + 1, line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "Vietnamese text in sources:\n{}", hits.join("\n"));
}
