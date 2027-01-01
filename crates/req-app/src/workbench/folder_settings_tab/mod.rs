//! The settings of a folder: base URL, auth, headers and variables that every request below it inherits, its hooks and
//! its description. Every edit is saved at once (typing is debounced), into `folder.json`, or `collection.json` for a
//! collection. A collection has no tab of this kind: its own settings show this view inside of theirs.

mod auth_view;
mod inputs;
mod tables_view;
mod view;

use super::hook_pane::HookPane;
use super::settings_part::SettingsPart;
use super::settings_saved::SaveState;
use super::settings_strip::SettingsTabs;
use crate::ui::ui_context_menu::OpenMenu;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::capture_approvals::save_folder_settings;
use req_core::folder_settings::{FolderSettings, Inherited, ignored_variables};
use req_core::item_path::ItemPath;
use req_core::request_model::KeyValue;
use req_core::workspace_store::Workspace;
use std::time::Duration;

use inputs::{Inputs, Row};

const TYPING_PAUSE: Duration = Duration::from_millis(500);

/// The saved settings changed: what open requests inherit is different now.
pub(crate) struct FolderSettingsChanged;

impl EventEmitter<FolderSettingsChanged> for FolderSettingsView {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Table {
    Headers,
    Variables,
}

pub(crate) struct FolderSettingsView {
    workspace: Workspace,
    path: ItemPath,
    /// As last loaded or saved: what the inputs are compared with.
    base: FolderSettings,
    inputs: Inputs,
    /// From the folder's own parents.
    inherited: Inherited,
    /// Names of variables here that have no effect.
    ignored: Vec<String>,
    error: Option<SharedString>,
    next_row: u64,
    pending: Option<Task<()>>,
    /// Saved with a button of its own.
    pub hooks: Entity<HookPane>,
    /// One of `SettingsPart::OF_FOLDER`.
    pub part: SettingsPart,
    /// Told by the host before it draws.
    width: f32,
    pub(in crate::workbench) save: SaveState,
    menu: OpenMenu,
    docs_preview: bool,
}

impl SettingsTabs for FolderSettingsView {
    fn show_part(&mut self, part: SettingsPart, _: &mut Window, cx: &mut Context<Self>) {
        self.show(part, cx);
    }

    fn tabs_menu(&mut self) -> &mut OpenMenu {
        &mut self.menu
    }
}

fn load(ws: &Workspace, path: &ItemPath) -> anyhow::Result<(FolderSettings, Inherited)> {
    Ok((ws.read_folder_settings(path)?, Inherited::load(ws, path.parent().as_ref())?))
}

/// Without an answer there is nothing to warn about: sending decides by itself.
fn ignored(ws: &Workspace, path: &ItemPath) -> Vec<String> {
    let all = ignored_variables(ws, path.collection()).unwrap_or_default();
    all.into_iter().filter(|(folder, _)| folder == path.as_str()).map(|(_, name)| name).collect()
}

impl FolderSettingsView {
    pub(crate) fn new(workspace: Workspace, path: ItemPath, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut next_row = 0;
        let (loaded, error) = match load(&workspace, &path) {
            Ok(loaded) => (loaded, None),
            Err(err) => (Default::default(), Some(format!("{err:#}").into())),
        };
        let inputs = Self::inputs(&loaded.0, &mut next_row, window, cx);
        let ignored = ignored(&workspace, &path);
        let hooks = cx.new(|cx| HookPane::of_folder(workspace.clone(), path.clone(), window, cx));
        // One that is written already is there to be read.
        let docs_preview = !loaded.0.docs.trim().is_empty();
        Self { workspace, path, inputs, ignored, base: loaded.0, inherited: loaded.1, error, next_row, pending: None, hooks, part: SettingsPart::Defaults, width: 0., save: SaveState::default(), menu: None, docs_preview }
    }

    pub(crate) fn show(&mut self, part: SettingsPart, cx: &mut Context<Self>) {
        self.part = part.in_folder();
        cx.notify();
    }

    fn table_mut(&mut self, table: Table) -> &mut Vec<Row> {
        match table {
            Table::Headers => &mut self.inputs.headers,
            Table::Variables => &mut self.inputs.variables,
        }
    }

    /// Each table ends with an empty row: typing in it makes it one of the others, and the next one appears.
    fn add_empty_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for table in [Table::Headers, Table::Variables] {
            if self.table_mut(table).last().is_none_or(|row| !row.is_empty(cx)) {
                let row = Self::row(table, &KeyValue::default(), &mut self.next_row, window, cx);
                self.table_mut(table).push(row);
                cx.notify();
            }
        }
    }

    fn schedule_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save = SaveState::Waiting;
        self.pending = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
        cx.notify();
    }

    /// Writes the inputs when they differ from the file. A file that could not be read is never
    /// overwritten.
    pub(crate) fn save_now(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        let mut current = self.current(cx);
        if current == self.base || self.error.is_some() {
            if self.save == SaveState::Waiting {
                self.save = self.error.clone().map_or(SaveState::Saved, SaveState::Failed);
                cx.notify();
            }
            return;
        }
        // The hooks as they are in the file by now: this save must not bring older ones back.
        let saved = self.workspace.read_folder_settings(&self.path).and_then(|in_file| {
            current.hooks = in_file.hooks;
            save_folder_settings(&self.workspace, &self.path, &current)
        });
        self.save = SaveState::of(&saved);
        match saved {
            Ok(()) => {
                self.base = current;
                self.ignored = ignored(&self.workspace, &self.path);
                cx.emit(FolderSettingsChanged);
            }
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
        cx.notify();
    }

    /// The tab follows its folder through a rename or move.
    pub(crate) fn set_path(&mut self, path: ItemPath, cx: &mut Context<Self>) {
        self.path = path.clone();
        self.hooks.update(cx, |hooks, cx| hooks.refresh(Some(path), cx));
        cx.notify();
    }

    /// Picks up what somebody else wrote, unless an edit is waiting to be saved.
    pub(crate) fn reload_if_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hooks.update(cx, |hooks, cx| hooks.follow_file(window, cx));
        if self.pending.is_some() {
            return;
        }
        match load(&self.workspace, &self.path) {
            Ok((settings, inherited)) => {
                self.inherited = inherited;
                self.ignored = ignored(&self.workspace, &self.path);
                self.error = None;
                self.base.hooks = settings.hooks.clone();
                if settings != self.base {
                    self.inputs = Self::inputs(&settings, &mut self.next_row, window, cx);
                    self.base = settings;
                }
            }
            Err(err) => self.error = Some(format!("{err:#}").into()),
        }
        cx.notify();
    }
}
