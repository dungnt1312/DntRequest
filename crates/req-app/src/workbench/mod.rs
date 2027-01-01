//! The request workbench: collection tree (left panel), request tabs with the editor and the
//! response (centre). This entity owns the open workspace folder, the tabs and the active
//! environment; the tree is its own entity (`tree_panel`) that talks to it through `TreeEvent`.
//! `AppRoot` places both and persists what `WorkbenchEvent::StateChanged` reports.

mod auth_section;
mod blocked_response_view;
mod body_section;
mod capture_confirmation;
mod check_dialog;
mod closed_tabs;
mod collection_settings_tab;
mod copy_as_code_dialog;
mod dev_start_hooks;
mod docs_section;
mod draft_persistence;
mod environment_choices;
mod environment_picker;
mod export_collection;
mod file_bodies_section;
mod find_in_tab;
mod folder_settings_tab;
mod graphql_section;
mod hook_pane;
mod import_environment_dialog;
mod import_file_dialogs;
mod import_openapi_dialog;
mod inherited_view;
mod key_value_table;
mod modals;
mod multipart_rows;
mod name_value_table;
mod oauth2_panel;
mod panel_context_bar;
mod paste_curl_into_url;
mod project_item_changes;
mod request_choice_row;
mod request_hooks;
mod request_line;
mod request_more_menu;
mod request_sections;
mod request_settings_section;
mod request_tab;
mod response_commands;
mod response_panel;
mod response_state;
mod rule_rows;
mod rules_sections;
mod run_tab;
mod run_tabs;

mod save_request_dialog;
mod send_and_save;
mod settings_page;
mod settings_part;
mod settings_saved;
mod settings_strip;
mod settings_tab_moves;
mod settings_tab_view;
mod settings_tabs;
#[cfg(test)]
mod settings_tabs_tests;
mod split_layout;
mod startup_migration;
mod tab_commands;
mod tab_history;
mod tab_inputs;
mod tab_lifecycle;
mod tab_menu;
mod tab_strip;
mod tab_strip_buttons;
mod tab_transfer;
mod tree_actions;
mod tree_events;
mod tree_panel;
mod variables;
mod websocket_tab;
mod welcome_view;
mod workbench_lookups;
mod workbench_start;
mod workbench_events;
mod workbench_view;
mod workspace_change_watcher;
mod wrapped_row;

use gpui_kit::*;
use key_value_table::TableKind;
use req_core::workspace_store::Workspace;
use request_tab::RequestTab;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
pub(crate) use project_item_changes::{ProjectItemChange, SingleTab};
pub(crate) use settings_part::SettingsPart;
pub(crate) use tree_panel::TreePanel;

pub(crate) use request_tab::Section;
pub(crate) use rules_sections::capture_source_label;
pub(crate) use response_panel::CopyAs;
pub(crate) use tab_menu::OtherPanel;
pub(crate) use tab_strip::TabDrag;
pub(crate) use tab_transfer::TabMove;
pub(crate) use workbench_events::{PanelPlace, WorkbenchEvent, WorkbenchState};
pub(crate) use tree_panel::method_color;

pub struct Workbench {
    pub(crate) workspace: Option<Workspace>,
    /// The project folder, also when it could not be opened.
    dir: std::path::PathBuf,
    /// The left panel.
    tree_panel: Entity<TreePanel>,
    pub(crate) tabs: Vec<RequestTab>,
    pub(crate) active: Option<u64>,
    /// Grows with every request the user opens, the active one included.
    pub(crate) opens: u64,
    pub(crate) settings_tabs: Vec<settings_tab_view::SettingsTab>,
    env_choice: BTreeMap<String, String>,
    env_view: environment_picker::EnvView,
    pub(crate) env_menu_open: bool,
    pub(crate) project_menu_open: bool,
    /// Method dropdown of the active tab.
    pub(crate) method_menu_open: bool,
    pub(crate) modal: Option<modals::Modal>,
    /// `change_counter()` value the tree was last loaded at.
    seen_changes: u64,
    pub(crate) focus: FocusHandle,
    /// Tabs closed by a delete, by trash entry id: its "Undo" reopens them.
    deleted_tabs: HashMap<String, tree_events::ClosedTabs>,
    /// Tabs closed by hand (Ctrl+Shift+T).
    closed: closed_tabs::Stack<closed_tabs::ClosedTab>,
    /// Who gets the keyboard back when the find bar closes.
    find_return: Option<(EntityId, FocusHandle)>,
    /// Keeps the active tab of the strip in view.
    pub(crate) tab_scroll: ScrollHandle,
    /// The open menu of the tab strip or of the request.
    tab_menu: crate::ui::ui_context_menu::OpenMenu,
    /// Variables of the environment in use, for chips, hover card, autocomplete and preview.
    vars: Rc<variables::VarView>,
    hover: Option<variables::HoverCard>,
    suggest: Option<variables::Suggest>,
    split: split_layout::Split,
    /// Chosen last in "Copy as code".
    snippet_language: req_core::code_snippet::SnippetLanguage,
    oauth: Option<oauth2_panel::ShownOAuth>,
    drafts: draft_persistence::Drafts,
    /// Where a request was saved last with the save dialog.
    last_save_folder: Option<String>,
    place: PanelPlace,
    /// (width, height) of its panel, told by `AppRoot` before it is drawn.
    pub(crate) size: (f32, f32),
    window_title: String,
    _subs: [Subscription; 2],
}

impl Workbench {
    pub fn tree_panel(&self) -> Entity<TreePanel> {
        self.tree_panel.clone()
    }

    pub fn state(&self, cx: &App) -> WorkbenchState {
        let path_of = |tab: &RequestTab| tab.path.as_ref().map(|p| p.as_str().to_string());
        WorkbenchState {
            environments: self.env_choice.clone(),
            open_tabs: self.tabs.iter().filter_map(path_of).collect(),
            active_tab: self.active_tab().and_then(path_of),
            collapsed_folders: self.tree_panel.read(cx).collapsed_folders(),
            request_share: self.split.share,
            side_by_side: self.split.side_by_side,
            last_save_folder: self.last_save_folder.clone(),
        }
    }

    pub fn workspace(&self) -> Option<Workspace> {
        self.workspace.clone()
    }

    /// Item path of the request shown in the active tab.
    pub fn active_request_path(&self) -> Option<String> {
        self.active_tab().and_then(|t| t.path.as_ref()).map(|p| p.as_str().to_string())
    }

    /// Re-reads the environments of the active collection now and the tree off the UI thread.
    pub(crate) fn reload_lists(&mut self, cx: &mut Context<Self>) {
        self.refresh_environment(cx);
        self.tree_panel.update(cx, |tree, cx| tree.reload(cx));
    }
}
