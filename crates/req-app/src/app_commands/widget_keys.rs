//! Keys that move inside a widget (lists, the tree). They are not commands, but they live here so
//! that every key of the app is written in this folder.

use super::TREE_CONTEXT;
use gpui_kit::*;

actions!(req_list, [ListUp, ListDown, ListPageUp, ListPageDown, ListFirst, ListLast, PickItem, PickInNewTab]);
actions!(tree_panel, [SelectUp, SelectDown, Fold, Unfold, OpenItem, CancelTree, FilterDown]);

pub const QUICK_OPEN_CONTEXT: &str = "QuickOpen";
pub const CHEAT_SHEET_CONTEXT: &str = "CheatSheet";
pub const TREE_FILTER_CONTEXT: &str = "TreeFilter";

pub const PICK_KEY: &str = "enter";
pub const PICK_NEW_TAB_KEY: &str = "ctrl-enter";

pub fn bind_widget_keys(cx: &mut App) {
    let list = Some("TreePanel && !Input && !ContextMenu");
    let quick = Some("QuickOpen > Input");
    let sheet = Some("CheatSheet > Input");
    let search = Some("WorkspaceSearch > Input");
    cx.bind_keys([
        KeyBinding::new("up", SelectUp, list),
        KeyBinding::new("down", SelectDown, list),
        KeyBinding::new("left", Fold, list),
        KeyBinding::new("right", Unfold, list),
        KeyBinding::new(PICK_KEY, OpenItem, list),
        // Also while an input has the keyboard: it passes Esc on.
        KeyBinding::new("escape", CancelTree, Some(TREE_CONTEXT)),
        KeyBinding::new("down", FilterDown, Some("TreeFilter > Input")),
        KeyBinding::new("up", ListUp, quick),
        KeyBinding::new("down", ListDown, quick),
        KeyBinding::new("pageup", ListPageUp, quick),
        KeyBinding::new("pagedown", ListPageDown, quick),
        KeyBinding::new("home", ListFirst, quick),
        KeyBinding::new("end", ListLast, quick),
        KeyBinding::new(PICK_KEY, PickItem, quick),
        KeyBinding::new(PICK_NEW_TAB_KEY, PickInNewTab, quick),
        KeyBinding::new("up", ListUp, sheet),
        KeyBinding::new("down", ListDown, sheet),
        KeyBinding::new("pageup", ListPageUp, sheet),
        KeyBinding::new("pagedown", ListPageDown, sheet),
        KeyBinding::new("up", ListUp, search),
        KeyBinding::new("down", ListDown, search),
    ]);
}
