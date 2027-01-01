//! The one settings tab of a collection: its environments with their variables and cookies, who may send and where to,
//! what its requests inherit, its hooks, its description and the rest. What it has in common with every other folder
//! (defaults, hooks, docs, the variables of all environments) is the settings view of its folder, shown inside.
//! Every edit is saved at once (typing is debounced); hooks have a button. Secret values live only in this view's
//! inputs and are gone when the tab closes.

mod agent_view;
mod allowed_hosts;
mod blocked_attempts;
mod command_editor;
mod command_editor_fields;
mod command_editor_form;
mod cookies;
mod environment_actions;
mod environment_list;
mod environment_page;
mod general_page;
mod policy_matrix;
mod unsaved_rows;
mod variable_editor;
mod variable_questions;
mod variable_saving;
mod variable_type;
mod variables_table;
mod view;
#[cfg(test)]
mod saving_tests;
#[cfg(test)]
mod unsaved_rows_and_file_tests;
#[cfg(test)]
mod unsaved_rows_tests;
#[cfg(test)]
mod view_tests;

use super::folder_settings_tab::FolderSettingsView;
use super::hook_pane::HookPane;
use super::settings_part::SettingsPart;
use super::settings_saved::SaveState;
use crate::ui::ui_context_menu::OpenMenu;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::caller_policy::CallerPolicy;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::collection_settings::CollectionSettings;
use req_core::folder_settings::ignored_variables;
use req_core::git_repository_trust::RepositoryAccess;
use req_core::request_log_query::LogRow;
use req_core::trusted_collection_store::{CaptureMode, TrustedCollection};
use req_core::workspace_store::Workspace;
use std::collections::BTreeMap;

/// What the workbench has to follow.
pub(crate) enum SettingsEvent {
    /// "Make default" was pressed: the panel selects it too.
    DefaultChosen(String),
    Renamed { from: String, to: String },
    Deleted(String),
    /// Environments were added, renamed, removed or changed.
    Changed,
}

impl EventEmitter<SettingsEvent> for CollectionSettingsView {}

pub(crate) struct CollectionSettingsView {
    /// Of the panel; told by it before it draws.
    width: f32,
    /// The settings of the folder that the collection is.
    pub shared: Entity<FolderSettingsView>,
    /// Those of `shared`.
    pub hooks: Entity<HookPane>,
    /// One of `SettingsPart::OF_COLLECTION`.
    part: SettingsPart,
    workspace: Workspace,
    collection: String,
    names: Vec<String>,
    default_environment: Option<String>,
    /// The user chose "All environments" in the list.
    all: bool,
    showing: environment_page::Showing,
    /// The environment as an agent reads it, in place of the fields.
    as_agent: bool,
    /// The environment being edited; `None` = what all of them share is shown.
    editor: Option<variable_editor::Editor>,
    /// By environment; never of the one in `editor`.
    unsaved: BTreeMap<String, unsaved_rows::UnsavedRows>,
    /// The empty row, once a narrow panel was asked for it.
    adding: Option<u64>,
    /// Open under one of its rows.
    command: Option<command_editor_fields::CommandEditor>,
    menu: OpenMenu,
    /// Of every environment: whether it is production, and what was chosen for each caller.
    policies: BTreeMap<String, (bool, CallerPolicy)>,
    hosts: Vec<String>,
    /// Those of them agents may send secrets to without a certificate check.
    unchecked_hosts: Vec<String>,
    capture: CaptureMode,
    host_input: Entity<InputState>,
    host_error: Option<SharedString>,
    prompt: Option<environment_actions::NamePrompt>,
    /// Environment whose deletion waits for a confirmation.
    confirm_delete: Option<String>,
    preview: Result<serde_json::Value, SharedString>,
    /// `None` without a request log.
    blocked: Option<Vec<LogRow>>,
    cookies: cookies::CookieList,
    /// Of the workspace, so the same in every collection.
    repository: RepositoryAccess,
    /// Folder variables that have no effect, as (folder, name).
    ignored: Vec<(String, String)>,
    error: Option<SharedString>,
    /// Of everything but the rows of `editor`, which have their own.
    save: SaveState,
    _subs: Vec<Subscription>,
}

/// Errors of the stores name things, never values, so they can be shown.
fn report<T>(result: anyhow::Result<T>, cx: &mut App) -> Option<T> {
    result.map_err(|err| ui_toast::show(Toast::error(format!("{err:#}")), cx)).ok()
}

impl CollectionSettingsView {
    pub(crate) fn new(workspace: Workspace, collection: String, environment: Option<String>, shared: Entity<FolderSettingsView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host_input = cx.new(|cx| InputState::new(window, cx).placeholder("example.com or *.example.com:8443"));
        let sub = cx.subscribe_in(&host_input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add_host(window, cx);
            }
        });
        let hooks = shared.read(cx).hooks.clone();
        // Their state is in the row of tabs.
        let follow = [cx.observe(&shared, |_, _, cx| cx.notify()), cx.observe(&hooks, |_, _, cx| cx.notify())];
        let mut this = Self {
            width: 0.,
            shared,
            hooks,
            part: SettingsPart::Environments,
            workspace,
            collection,
            names: Vec::new(),
            default_environment: None,
            all: false,
            showing: Default::default(),
            as_agent: false,
            editor: None,
            unsaved: BTreeMap::new(),
            adding: None,
            command: None,
            menu: None,
            policies: BTreeMap::new(),
            hosts: Vec::new(),
            unchecked_hosts: Vec::new(),
            capture: CaptureMode::default(),
            host_input,
            host_error: None,
            prompt: None,
            confirm_delete: None,
            preview: Ok(serde_json::Value::Null),
            blocked: None,
            cookies: Default::default(),
            repository: RepositoryAccess::NotNeeded,
            ignored: Vec::new(),
            error: None,
            save: SaveState::default(),
            _subs: [sub].into_iter().chain(follow).collect(),
        };
        this.reload_meta();
        this.edit_first(environment, window, cx);
        this.turn_to(SettingsPart::Environments, cx);
        this.reload_repository(cx);
        this.watch_log(cx);
        this
    }

    fn store(&self) -> anyhow::Result<CollectionEnvironments> {
        CollectionEnvironments::open(&self.workspace, &self.collection)
    }

    fn trusted(&self) -> anyhow::Result<TrustedCollection> {
        TrustedCollection::open(&self.workspace, &self.collection)
    }

    /// `report` for what was to be kept: also says so in the row of tabs.
    fn kept<T>(&mut self, result: anyhow::Result<T>, cx: &mut Context<Self>) -> Option<T> {
        self.save = SaveState::of(&result);
        cx.notify();
        report(result, cx)
    }

    /// The tab follows its collection through a rename.
    pub(crate) fn set_collection(&mut self, collection: String, cx: &mut Context<Self>) {
        self.collection = collection;
        if let Ok(folder) = req_core::item_path::ItemPath::parse(&self.collection) {
            self.shared.update(cx, |shared, cx| shared.set_path(folder, cx));
        }
        cx.notify();
    }

    /// The `wanted` environment, else the default one, else the first.
    fn edit_first(&mut self, wanted: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let known = |name: &String| self.names.contains(name);
        if let Some(name) = wanted.filter(known).or_else(|| self.default_environment.clone().filter(known)).or_else(|| self.names.first().cloned()) {
            self.edit(&name, window, cx);
        }
    }

    /// Everything but the variable inputs.
    fn reload_meta(&mut self) {
        let loaded = (|| {
            let names = self.store()?.list()?;
            let default = CollectionSettings::load_or_create(&self.workspace, &self.collection)?.default_environment;
            let trusted = self.trusted()?;
            anyhow::Ok((names, default, trusted))
        })();
        match loaded {
            Ok((names, default, trusted)) => {
                self.default_environment = default.and_then(|d| names.iter().find(|n| n.eq_ignore_ascii_case(&d)).cloned());
                self.names = names;
                self.unsaved.retain(|name, _| self.names.contains(name));
                self.hosts = trusted.allowed_hosts().to_vec();
                self.unchecked_hosts = trusted.hosts_without_certificate_check();
                self.capture = trusted.capture_mode();
                self.policies = self.names.iter().map(|name| (name.clone(), trusted.environment_policy(name))).collect();
                self.error = None;
            }
            Err(err) => self.error = Some(format!("{err:#}").into()),
        }
        self.ignored = ignored_variables(&self.workspace, &self.collection).unwrap_or_default();
        self.reload_cookies();
    }
}
