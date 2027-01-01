//! The `.bru` text format: `name {` … `}` blocks, each a dictionary, a text, or a list of secrets.

/// One block; `text` is what stands between the braces, without its indent.
pub(crate) struct Block {
    pub name: String,
    pub text: String,
}

/// Blocks in file order. A line outside any block is ignored.
pub(crate) fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    while let Some(line) = lines.next() {
        // `vars:secret [` … `]` lists names.
        let Some((name, close)) = line.strip_suffix('{').map(|n| (n, "}")).or_else(|| line.strip_suffix('[').map(|n| (n, "]"))) else { continue };
        let mut inner = Vec::new();
        for line in lines.by_ref() {
            // Content is indented, so a brace in the first column ends the block.
            if line.trim_end() == close {
                break;
            }
            inner.push(line.strip_prefix("  ").unwrap_or(line));
        }
        out.push(Block { name: name.trim().to_string(), text: inner.join("\n") });
    }
    out
}

impl Block {
    /// `key: value` lines; a leading `~` switches one off.
    pub fn rows(&self) -> impl Iterator<Item = (String, String, bool)> {
        self.text.lines().filter_map(|line| {
            let line = line.trim();
            let (on, line) = line.strip_prefix('~').map_or((true, line), |rest| (false, rest));
            let (key, value) = line.split_once(':')?;
            Some((key.trim().trim_matches('"').to_string(), value.trim().to_string(), on))
        })
    }

    pub fn get(&self, key: &str) -> String {
        self.rows().find(|(name, _, _)| name == key).map(|(_, value, _)| value).unwrap_or_default()
    }

    /// Names of a `[` … `]` list.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.text.split([',', '\n']).map(|n| n.trim().trim_start_matches('~')).filter(|n| !n.is_empty())
    }
}
