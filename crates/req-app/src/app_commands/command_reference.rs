//! The registry as a readable list, grouped by category: the cheat sheet and Settings > Shortcuts.

use super::{COMMANDS, Category, CommandId, key_label, key_parts};

pub struct ReferenceRow {
    pub title: String,
    /// Each shortcut as its key labels.
    pub shortcuts: Vec<Vec<String>>,
}

pub struct ReferenceGroup {
    pub category: Category,
    pub rows: Vec<ReferenceRow>,
}

/// Commands with keys whose title, category or keys contain every word of `filter`.
pub fn reference_groups(filter: &str) -> Vec<ReferenceGroup> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let numbered = |id: CommandId| (CommandId::FocusPanel1 as usize..=CommandId::FocusPanel3 as usize).contains(&(id as usize));
    Category::ALL
        .into_iter()
        .filter_map(|category| {
            let rows: Vec<ReferenceRow> = COMMANDS
                .iter()
                .filter(|c| c.category == category && !c.default_keys.is_empty())
                // "Focus panel 1..3" is one line.
                .filter(|c| !numbered(c.id) || c.id == CommandId::FocusPanel1)
                .filter_map(|c| {
                    let (title, keys) = if c.id == CommandId::FocusPanel1 {
                        let last = super::command(CommandId::FocusPanel3).default_keys[0];
                        ("Focus panel 1 to 3".to_string(), vec![c.default_keys[0], last])
                    } else {
                        (c.title.to_string(), c.default_keys.to_vec())
                    };
                    let labels: Vec<String> = keys.iter().map(|k| key_label(k)).collect();
                    let text = format!("{title} {} {}", category.label(), labels.join(" ")).to_lowercase();
                    words.iter().all(|w| text.contains(w)).then(|| ReferenceRow { title, shortcuts: keys.iter().map(|k| key_parts(k)).collect() })
                })
                .collect();
            (!rows.is_empty()).then_some(ReferenceGroup { category, rows })
        })
        .collect()
}
