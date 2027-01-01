//! Every command of the app, one line each: id (also the GPUI action), category, where its keys
//! work, default keys and title. Key bindings, tooltips, menu hints, the palette, the cheat sheet
//! and Settings > Shortcuts all read this table; no command key is written anywhere else.

use super::{AppCommand, Category, Scope, bind, boxed};

macro_rules! commands {
    ($($id:ident, $category:ident, $scope:ident, [$($key:literal),*], $title:literal;)*) => {
        /// One GPUI action per command, same name as its `CommandId`.
        pub mod actions {
            use gpui_kit::*;
            actions!(req_app, [$($id),*]);
        }

        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum CommandId { $($id),* }

        /// In `CommandId` order.
        pub static COMMANDS: &[AppCommand] = &[$(AppCommand {
            id: CommandId::$id,
            title: $title,
            category: Category::$category,
            default_keys: &[$($key),*],
            scope: Scope::$scope,
            action: boxed::<actions::$id>,
            bind: bind::<actions::$id>,
        }),*];
    };
}

commands! {
    SendRequest, Request, Global, ["ctrl-enter"], "Send request";
    SaveRequest, Request, Global, ["ctrl-s"], "Save request";
    SaveRequestAs, Request, Global, ["ctrl-alt-s"], "Save request as…";
    SaveAll, Request, Global, ["ctrl-shift-s"], "Save all requests";
    NewRequest, Request, Global, ["ctrl-t", "ctrl-n"], "New request";
    CopyAsCurl, Request, Global, [], "Copy request as cURL";
    CopyAsCode, Request, Global, ["ctrl-shift-c"], "Copy request as code";
    ImportRequest, Request, Global, [], "Import file or cURL";
    FocusUrl, Request, Global, ["ctrl-u", "alt-d"], "Focus the URL";
    ShowParams, Request, Global, ["alt-1"], "Show Params";
    ShowHeaders, Request, Global, ["alt-2"], "Show Headers";
    ShowAuth, Request, Global, ["alt-3"], "Show Auth";
    ShowBody, Request, Global, ["alt-4"], "Show Body";
    ShowDocs, Request, Global, ["alt-5"], "Show Docs";
    ShowRequestSettings, Request, Global, ["alt-6"], "Show request Settings";
    ShowCaptures, Request, Global, ["alt-7"], "Show Captures";
    ShowAssertions, Request, Global, ["alt-8"], "Show Assertions";
    ShowHooks, Request, Global, ["alt-9"], "Show Hooks";
    FormatBody, Request, Global, ["shift-alt-f"], "Format body";
    RunFolder, Request, Global, ["ctrl-shift-r"], "Run folder or collection";
    UndoEdit, Request, Global, ["ctrl-z"], "Undo table and option changes";
    RedoEdit, Request, Global, ["ctrl-y", "ctrl-shift-z"], "Redo table and option changes";

    FilterResponse, Response, Global, ["ctrl-shift-j"], "Filter the response (JSONPath or text)";
    ToggleTreeView, Response, Global, ["alt-t"], "Response: Tree view / Pretty";
    ToggleWordWrap, Response, Global, ["alt-z"], "Response: word wrap";
    ToggleLineNumbers, Response, Global, [], "Response: line numbers";
    ResponseHistory, Response, Global, ["ctrl-shift-h"], "Response history and diff";
    SaveAsExample, Response, Global, [], "Save response as example";
    CopyResponseBody, Response, Global, [], "Copy response body";
    CopySentAsCurl, Response, Global, [], "Copy sent request as cURL";
    CopyAsMarkdown, Response, Global, [], "Copy request and response as Markdown";

    CloseTab, Tabs, Global, ["ctrl-w"], "Close tab";
    ReopenClosedTab, Tabs, Global, ["ctrl-shift-t"], "Reopen closed tab";
    NextTab, Tabs, Global, ["ctrl-tab", "ctrl-pagedown"], "Next tab";
    PreviousTab, Tabs, Global, ["ctrl-shift-tab", "ctrl-pageup"], "Previous tab";
    GoToTab1, Tabs, Global, [], "Go to tab 1";
    GoToTab2, Tabs, Global, [], "Go to tab 2";
    GoToTab3, Tabs, Global, [], "Go to tab 3";
    GoToTab4, Tabs, Global, [], "Go to tab 4";
    GoToTab5, Tabs, Global, [], "Go to tab 5";
    GoToTab6, Tabs, Global, [], "Go to tab 6";
    GoToTab7, Tabs, Global, [], "Go to tab 7";
    GoToTab8, Tabs, Global, [], "Go to tab 8";
    GoToLastTab, Tabs, Global, ["ctrl-9"], "Go to the last tab";
    SplitRight, Tabs, Global, ["ctrl-\\"], "Split right";
    // No key: on Windows Shift+\ reaches the app as the character it types, so Ctrl+Shift+\ is no key of its own, and
    // Ctrl+Alt is AltGr, with which \ types a character on some layouts (US-International).
    SplitDown, Tabs, Global, [], "Split down";
    FocusPanel1, Tabs, Global, ["ctrl-1"], "Focus panel 1";
    FocusPanel2, Tabs, Global, ["ctrl-2"], "Focus panel 2";
    FocusPanel3, Tabs, Global, ["ctrl-3"], "Focus panel 3";
    MoveTabToNextPanel, Tabs, Global, [], "Move tab to the next panel";
    ClosePanel, Tabs, Global, [], "Close panel";

    QuickOpen, Search, Global, ["ctrl-k", "ctrl-p"], "Quick open request";
    CommandPalette, Search, Global, ["ctrl-shift-p"], "Command palette";
    SearchWorkspace, Search, Global, ["ctrl-shift-f"], "Search in workspace";
    FindInTab, Search, Global, ["ctrl-f"], "Find in request / response";
    FindNext, Search, Global, ["f3"], "Next match";
    FindPrevious, Search, Global, ["shift-f3"], "Previous match";
    FocusTreeFilter, Search, Global, ["ctrl-shift-e"], "Filter the collection tree";
    SearchMatchCase, Search, WorkspaceSearch, ["alt-c"], "Workspace search: match case";
    SearchWholeWord, Search, WorkspaceSearch, ["alt-w"], "Workspace search: whole word";
    SearchRegex, Search, WorkspaceSearch, ["alt-r"], "Workspace search: regular expression";

    SwitchEnvironment, Environment, Global, ["ctrl-e"], "Switch environment";
    EditEnvironments, Environment, Global, [], "Edit environments";

    OpenWorkspace, View, Global, [], "Open project folder";
    ToggleSidebar, View, Global, ["ctrl-b"], "Show / hide the collection tree";
    ToggleLayout, View, Global, ["alt-l"], "Toggle layout";
    ToggleChat, View, Global, ["ctrl-l"], "Show / hide the AI assistant";
    TogglePin, View, Global, ["ctrl-shift-a"], "Keep window on top";
    ToggleTheme, View, Global, [], "Toggle light / dark theme";
    OpenMonitor, View, Global, ["ctrl-m"], "Open Monitor";
    OpenApprovals, View, Global, ["ctrl-shift-m"], "Open Approvals";
    OpenSettings, View, Global, ["ctrl-,"], "Open Settings";
    ManageProfiles, View, Global, [], "Profiles…";
    NewProfile, View, Global, [], "New profile…";
    ShowShortcuts, View, Global, ["ctrl-/", "f1"], "Keyboard shortcuts";
    CloseOverlays, View, Global, ["escape"], "Close the top layer";

    NewCollection, Tree, Global, [], "New collection";
    RenameItem, Tree, Tree, ["f2"], "Rename selected item (tree)";
    DuplicateItem, Tree, Tree, ["ctrl-d"], "Duplicate selected request (tree)";
    DeleteItem, Tree, Tree, ["delete"], "Delete selected item (tree)";
}
