//! The command registry: what the app can do, what it is called and which keys do it.

mod command_reference;
mod command_table;
mod key_labels;
mod widget_keys;

pub use command_reference::{ReferenceGroup, reference_groups};
pub use command_table::{COMMANDS, CommandId, actions};
pub use key_labels::{key_label, key_parts, shortcut, with_shortcut};
pub use widget_keys::*;

use gpui_kit::*;

/// Key context of the root element; `Scope::Global` bindings apply inside it.
pub const ROOT_CONTEXT: &str = "ReqRoot";
pub const TREE_CONTEXT: &str = "TreePanel";
pub const SEARCH_CONTEXT: &str = "WorkspaceSearch";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Request,
    Tabs,
    Search,
    Environment,
    View,
    Tree,
    Response,
}

impl Category {
    pub const ALL: [Category; 7] = [Category::Request, Category::Tabs, Category::Search, Category::Environment, Category::View, Category::Tree, Category::Response];

    pub fn label(self) -> &'static str {
        match self {
            Category::Request => "Request",
            Category::Tabs => "Tabs",
            Category::Search => "Search",
            Category::Environment => "Environment",
            Category::View => "View",
            Category::Tree => "Collection tree",
            Category::Response => "Response",
        }
    }
}

/// Where the keys of a command are live.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Scope {
    /// Anywhere in the main window, also while typing.
    Global,
    /// The tree has the keyboard and no text input does.
    Tree,
    /// The workspace search box has the keyboard.
    WorkspaceSearch,
}

impl Scope {
    fn context(self) -> &'static str {
        match self {
            Scope::Global => ROOT_CONTEXT,
            Scope::Tree => "TreePanel && !Input && !ContextMenu",
            Scope::WorkspaceSearch => "WorkspaceSearch > Input",
        }
    }
}

pub struct AppCommand {
    pub id: CommandId,
    pub title: &'static str,
    pub category: Category,
    /// GPUI keystrokes; the first is the one shown in tooltips and menus.
    pub default_keys: &'static [&'static str],
    pub scope: Scope,
    action: fn() -> Box<dyn Action>,
    bind: fn(&'static str, &'static str) -> KeyBinding,
}

impl AppCommand {
    pub fn action(&self) -> Box<dyn Action> {
        (self.action)()
    }
}

fn boxed<A: Action + Default>() -> Box<dyn Action> {
    Box::new(A::default())
}

fn bind<A: Action + Default>(keys: &'static str, context: &'static str) -> KeyBinding {
    KeyBinding::new(keys, A::default(), Some(context))
}

pub fn command(id: CommandId) -> &'static AppCommand {
    &COMMANDS[id as usize]
}

pub fn bind_command_keys(cx: &mut App) {
    cx.bind_keys(COMMANDS.iter().flat_map(|c| c.default_keys.iter().map(|keys| (c.bind)(keys, c.scope.context()))));
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS, CommandId, command, reference_groups, shortcut};
    use gpui_kit::Keystroke;
    use std::collections::HashMap;

    #[test]
    fn no_two_commands_share_a_key_in_one_context() {
        let mut seen = HashMap::new();
        for c in COMMANDS {
            for keys in c.default_keys {
                let stroke = Keystroke::parse(keys).unwrap_or_else(|e| panic!("{keys}: {e}"));
                if let Some(other) = seen.insert((c.scope, format!("{:?} {}", stroke.modifiers, stroke.key)), c.id) {
                    panic!("{keys} is bound to both {other:?} and {:?}", c.id);
                }
            }
        }
    }

    #[test]
    fn every_command_has_a_title_and_sits_at_its_id() {
        for c in COMMANDS {
            assert!(!c.title.trim().is_empty(), "{:?} has no title", c.id);
            assert_eq!(command(c.id).id, c.id);
        }
    }

    #[test]
    fn focus_panel_is_one_row() {
        let groups = reference_groups("");
        let rows: Vec<_> = groups[1].rows.iter().filter(|r| r.title.starts_with("Focus panel")).collect();
        assert_eq!((rows.len(), rows[0].title.as_str(), rows[0].shortcuts[0].join("+").as_str(), rows[0].shortcuts[1].join("+").as_str()), (1, "Focus panel 1 to 3", "Ctrl+1", "Ctrl+3"));
        assert!(!groups[1].rows.iter().any(|r| r.title.starts_with("Go to tab")), "without keys they are in the palette only");
    }

    #[test]
    fn the_old_keys_are_free_of_doubles() {
        let having = |keys: &str| COMMANDS.iter().filter(|c| c.default_keys.contains(&keys)).map(|c| c.id).collect::<Vec<_>>();
        assert_eq!((having("ctrl-\\"), having("alt-l")), (vec![CommandId::SplitRight], vec![CommandId::ToggleLayout]));
        assert_eq!([having("ctrl-1"), having("ctrl-2"), having("ctrl-3")], [[CommandId::FocusPanel1], [CommandId::FocusPanel2], [CommandId::FocusPanel3]]);
        assert!((4..=8).all(|n| having(&format!("ctrl-{n}")).is_empty()));
        assert_eq!(having("ctrl-9"), [CommandId::GoToLastTab]);
        // With AltGr these type characters.
        let types = |keys: &&str| keys.contains("ctrl") && keys.contains("alt") && keys.ends_with(|c: char| c.is_ascii_digit());
        assert!(!COMMANDS.iter().any(|c| c.default_keys.iter().any(|keys| types(keys))));
    }

    #[test]
    fn labels_and_reference() {
        assert_eq!(shortcut(CommandId::SendRequest).as_deref(), Some("Ctrl+Enter"));
        assert_eq!(shortcut(CommandId::CopyAsCurl), None);
        let found = reference_groups("ctrl shift p");
        assert!(found.iter().any(|g| g.rows.iter().any(|r| r.title == "Command palette")));
        assert!(reference_groups("zzzz").is_empty());
    }
}
