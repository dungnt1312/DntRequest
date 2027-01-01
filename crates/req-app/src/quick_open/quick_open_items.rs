//! What the quick-open box shows for a query: its mode (first character), the result rows, and
//! how the list cursor moves. No UI here.

use crate::app_commands::{COMMANDS, CommandId};
use crate::app_root::AppRoot;
use req_core::fuzzy_match::fuzzy_text;
use req_core::item_path::ItemPath;
use req_core::request_search_index::RequestIndex;
use std::ops::Range;

/// Rows kept; typing narrows further.
pub(super) const LIMIT: usize = 100;
/// Rows PageUp / PageDown jump.
pub(super) const PAGE: isize = 8;

#[derive(Debug, PartialEq)]
pub(super) enum Mode {
    Requests,
    /// "@post users": only that method.
    Method(String),
    Commands,
    Environments,
}

/// (mode, the text to match).
pub(super) fn parse(query: &str) -> (Mode, &str) {
    let query = query.trim_start();
    if let Some(rest) = query.strip_prefix('>') {
        (Mode::Commands, rest.trim())
    } else if let Some(rest) = query.strip_prefix('#') {
        (Mode::Environments, rest.trim())
    } else if let Some(rest) = query.strip_prefix('@') {
        let (method, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        (Mode::Method(method.to_string()), rest.trim())
    } else {
        (Mode::Requests, query.trim())
    }
}

#[derive(Clone, Debug)]
pub(super) enum Item {
    Request { path: ItemPath, method: String, name: String, folder: String, url: String, name_marks: Vec<Range<usize>>, folder_marks: Vec<Range<usize>>, url_marks: Vec<Range<usize>> },
    Command { id: CommandId, title: &'static str, marks: Vec<Range<usize>> },
    Environment { name: Option<String>, current: bool, marks: Vec<Range<usize>> },
}

pub(super) fn requests(index: &RequestIndex, text: &str, method: Option<&str>, recent: &[String]) -> Vec<Item> {
    index
        .search(text, method, recent, LIMIT)
        .into_iter()
        .map(|hit| {
            let entry = &index.entries[hit.entry];
            Item::Request {
                path: entry.path.clone(),
                method: entry.method.clone(),
                name: entry.name().to_string(),
                folder: entry.folder().to_string(),
                url: entry.url.clone(),
                name_marks: hit.name,
                folder_marks: hit.folder,
                url_marks: hit.url,
            }
        })
        .collect()
}

/// Matching commands, best first; in registry order without a query.
pub(super) fn commands(text: &str) -> Vec<Item> {
    let mut found: Vec<(i32, Item)> = COMMANDS
        .iter()
        .filter(|c| AppRoot::offered_in_palette(c.id))
        .filter_map(|c| fuzzy_text(text, c.title).map(|(score, marks)| (score, Item::Command { id: c.id, title: c.title, marks })))
        .collect();
    found.sort_by_key(|(score, _)| -score);
    found.into_iter().map(|(_, item)| item).collect()
}

/// Requests kept when commands match too: those must not be far below.
const REQUESTS_ABOVE_COMMANDS: usize = 20;
const COMMANDS_BELOW_REQUESTS: usize = 8;

/// A query without a prefix: requests, then commands. Each group has its own ranking, so even an exact command stays
/// below the requests.
pub(super) fn requests_then_commands(index: &RequestIndex, text: &str, recent: &[String]) -> Vec<Item> {
    let mut items = requests(index, text, None, recent);
    if text.is_empty() {
        return items;
    }
    let mut found = commands(text);
    if !found.is_empty() {
        items.truncate(REQUESTS_ABOVE_COMMANDS);
        found.truncate(COMMANDS_BELOW_REQUESTS);
        items.append(&mut found);
    }
    items
}

/// Where the title "Commands" stands: above the first one, when the list is not about commands only.
pub(super) fn commands_title_at(mode: &Mode, items: &[Item]) -> Option<usize> {
    if *mode != Mode::Requests {
        return None;
    }
    items.iter().position(|item| matches!(item, Item::Command { .. }))
}

pub(super) const NO_ENVIRONMENT: &str = "No environment";

pub(super) fn environments(text: &str, names: &[String], current: Option<&str>) -> Vec<Item> {
    std::iter::once(None)
        .chain(names.iter().map(Some))
        .filter_map(|name| {
            let (_, marks) = fuzzy_text(text, name.map_or(NO_ENVIRONMENT, String::as_str))?;
            Some(Item::Environment { current: name.map(String::as_str) == current, name: name.cloned(), marks })
        })
        .collect()
}

/// The cursor after moving by `step`, kept inside the list.
pub(super) fn moved(selected: usize, step: isize, len: usize) -> usize {
    (selected as isize).saturating_add(step).clamp(0, len.saturating_sub(1) as isize) as usize
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS_BELOW_REQUESTS, Item, Mode, REQUESTS_ABOVE_COMMANDS, commands, commands_title_at, environments, moved, parse, requests_then_commands};
    use req_core::item_path::ItemPath;
    use req_core::request_model::RequestDoc;
    use req_core::request_search_index::RequestIndex;
    use req_core::workspace_store::Workspace;

    fn index(name: &str, paths: &[String]) -> RequestIndex {
        let dir = std::env::temp_dir().join(format!("req-quick-open-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ws = Workspace::open(&dir).unwrap();
        for path in paths {
            ws.write_request(&ItemPath::parse(path).unwrap(), &RequestDoc { url: "https://api.test".into(), ..Default::default() }).unwrap();
        }
        let index = RequestIndex::build(&ws).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        index
    }

    fn titles(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                Item::Request { path, .. } => path.to_string(),
                Item::Command { title, .. } => format!("> {title}"),
                Item::Environment { .. } => "environment".into(),
            })
            .collect()
    }

    #[test]
    fn commands_are_found_without_the_prefix_below_the_requests() {
        // The first one matches in scattered letters only, the second as a whole.
        let index = index("mixed", &["shop/s-e-t-t-i-n-g-s".into(), "shop/settings".into(), "shop/orders".into()]);
        let found = titles(&requests_then_commands(&index, "settings", &[]));
        assert_eq!(found[..2], ["shop/settings", "shop/s-e-t-t-i-n-g-s"]);
        let below: Vec<String> = titles(&commands("settings")).into_iter().take(COMMANDS_BELOW_REQUESTS).collect();
        assert!(!below.is_empty() && below.iter().any(|title| title.to_lowercase().contains("settings")));
        assert_eq!(found[2..], below);
    }

    #[test]
    fn many_requests_do_not_hide_the_commands_and_no_query_shows_none() {
        let paths: Vec<String> = (0..40).map(|n| format!("shop/settings {n}")).collect();
        let index = index("many", &paths);
        let found = requests_then_commands(&index, "settings", &[]);
        assert_eq!(commands_title_at(&Mode::Requests, &found), Some(REQUESTS_ABOVE_COMMANDS));
        assert_eq!(commands_title_at(&Mode::Commands, &commands("settings")), None);
        // Nothing is cut where no command matches.
        assert_eq!(requests_then_commands(&index, "shop/settings", &[]).len(), 40);
        assert!(!requests_then_commands(&index, "", &[]).iter().any(|item| matches!(item, Item::Command { .. })));
    }

    #[test]
    fn the_better_command_comes_first() {
        let all = titles(&commands(""));
        for title in &all {
            assert_eq!(titles(&commands(title.trim_start_matches("> ")))[0], *title, "the exact name");
        }
        assert!(all.len() > 10);
    }

    #[test]
    fn first_character_picks_the_mode() {
        assert_eq!(parse("users"), (Mode::Requests, "users"));
        assert_eq!(parse("> save"), (Mode::Commands, "save"));
        assert_eq!(parse("#pro"), (Mode::Environments, "pro"));
        assert_eq!(parse("@post users list"), (Mode::Method("post".into()), "users list"));
        assert_eq!(parse("@"), (Mode::Method(String::new()), ""));
    }

    #[test]
    fn environments_include_none_and_mark_the_current() {
        let items = environments("", &["local".into(), "prod".into()], Some("prod"));
        let current: Vec<bool> = items.iter().map(|i| matches!(i, Item::Environment { current: true, .. })).collect();
        assert_eq!(current, [false, false, true]);
        assert_eq!(environments("prd", &["local".into(), "prod".into()], None).len(), 1);
    }

    #[test]
    fn the_cursor_stays_inside() {
        assert_eq!([moved(0, -1, 5), moved(4, 1, 5), moved(1, 8, 5), moved(3, isize::MIN, 5), moved(0, isize::MAX, 5), moved(0, 1, 0)], [0, 4, 4, 0, 4, 0]);
    }
}
