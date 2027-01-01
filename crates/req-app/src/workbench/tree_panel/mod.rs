//! The left panel as its own entity: the collection tree (filter, keyboard, inline rename, context
//! menu, drag-and-drop) and the send history. It owns expand state, selection and filter text,
//! loads the tree off the UI thread and tells `Workbench` what to do through `TreeEvent`, so
//! hovering or folding never re-renders the editor.

mod search_panel;
mod search_panel_view;
mod tree_commands;
mod tree_drag_drop;
mod tree_drop_rules;
mod tree_examples;
mod tree_folder_color;
mod tree_filter;
mod tree_git_hint;
mod tree_history;
mod tree_keyboard;
mod tree_menu;
mod tree_rename;
mod tree_row_frame;
mod tree_rows;

pub(crate) use tree_history::method_color;
pub(crate) use tree_filter::{Row, ambiguous_folder, matches_filter, retarget, visible_rows};
pub(crate) use tree_keyboard::{Nav, NavKey, navigate};
pub(crate) use tree_row_frame::{fold_arrow, folder_icon, row_indent, tree_row_frame};

use super::settings_part::SettingsPart;
use crate::ui::ui_context_menu::ContextMenu;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::folder_colors::FolderColors;
use req_core::git_hint_dismissal::GitHintDismissal;
use req_core::git_repository_trust::RepositoryAccess;
use req_core::git_status_markers::{GitMarks, read_workspace_marks};
use req_core::item_path::ItemPath;
use req_core::request_log_query::LogRow;
use req_core::request_model::RequestDoc;
use req_core::workspace_store::{TreeNode, Workspace};
use std::collections::HashSet;

/// What the panel asks of (or reports to) the workbench.
pub enum TreeEvent {
    /// Single click or Enter: shown in the preview tab.
    OpenRequest(ItemPath),
    /// Double click: a tab of its own.
    KeepRequest(ItemPath),
    /// A saved response example, in the tab of its request.
    OpenExample { path: ItemPath, label: String },
    /// A workspace search result.
    OpenHit { path: ItemPath, field: req_core::workspace_search::SearchField },
    /// A history entry whose request is not saved, as an unsaved tab.
    OpenDraft(RequestDoc),
    NewDraft,
    NewRequest { parent: Option<ItemPath> },
    NewFolder { parent: Option<ItemPath> },
    Import,
    NewWebSocket { parent: Option<ItemPath> },
    /// A collection as a Postman file.
    Export(String),
    /// Of a folder or a collection. `None` = whatever they showed last.
    Settings(ItemPath, Option<SettingsPart>),
    /// The Run tab of a folder or collection.
    RunFolder(ItemPath),
    Duplicate(ItemPath),
    /// "Run every N minutes" of a saved request or folder.
    ScheduleCheck { path: ItemPath, is_folder: bool },
    Delete { path: ItemPath, is_folder: bool },
    /// Already done on disk; open tabs must follow.
    Renamed { from: ItemPath, to: ItemPath, is_folder: bool },
    Moved { from: ItemPath, to: ItemPath, is_folder: bool },
    /// Folded folders changed (to be remembered).
    ExpandChanged,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideView {
    Collections,
    History,
    Search,
}

pub struct TreePanel {
    workspace: Option<Workspace>,
    /// Why the workspace folder could not be opened or read.
    error: Option<SharedString>,
    tree: Vec<TreeNode>,
    /// False until the first load ends.
    loaded: bool,
    /// A result of an older load is dropped.
    load_generation: u64,
    collapsed: HashSet<String>,
    /// Read with the tree.
    colors: FolderColors,
    /// Keyboard cursor: (path, is folder).
    selected: Option<(ItemPath, bool)>,
    /// Request shown in the active tab.
    active: Option<ItemPath>,
    /// What differs from the last commit, when the workspace is in a git repository.
    git: GitMarks,
    /// Why there are none, when the repository lies outside the workspace.
    repository: RepositoryAccess,
    /// The "Git marks are off" row the user put away.
    git_hint: GitHintDismissal,
    view: SideView,
    history: Vec<LogRow>,
    /// Saved response examples of the active request.
    examples: Vec<String>,
    filter: Entity<InputState>,
    search: Entity<search_panel::SearchPanel>,
    _search_sub: Subscription,
    rename: Option<tree_rename::Rename>,
    menu: Option<(Entity<ContextMenu>, Subscription)>,
    drop_target: Option<tree_drop_rules::DropTarget>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _filter_sub: Subscription,
    _activation_sub: Subscription,
}

impl EventEmitter<TreeEvent> for TreePanel {}

impl TreePanel {
    pub fn new(workspace: Option<Workspace>, error: Option<String>, collapsed: &[String], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter requests"));
        let filter_sub = cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => this.filter_changed(cx),
            InputEvent::PressEnter { .. } => this.open_selected(cx),
            _ => {}
        });
        let search = cx.new(|cx| search_panel::SearchPanel::new(workspace.clone(), window, cx));
        let search_sub = cx.subscribe(&search, |_, _, hit: &search_panel::OpenHit, cx| cx.emit(TreeEvent::OpenHit { path: hit.path.clone(), field: hit.field }));
        Self {
            search,
            _search_sub: search_sub,
            git_hint: workspace.as_ref().map(GitHintDismissal::load).unwrap_or_default(),
            workspace,
            error: error.map(Into::into),
            tree: Vec::new(),
            loaded: false,
            load_generation: 0,
            collapsed: collapsed.iter().cloned().collect(),
            colors: FolderColors::default(),
            selected: None,
            active: None,
            git: GitMarks::default(),
            repository: RepositoryAccess::NotNeeded,
            view: SideView::Collections,
            history: Vec::new(),
            examples: Vec::new(),
            filter,
            rename: None,
            menu: None,
            drop_target: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _filter_sub: filter_sub,
            // Commits and edits are made in other programs: looked at again when the user is back.
            _activation_sub: cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.reload_git_marks(cx);
                }
            }),
        }
    }

    pub fn folder_colors(&self) -> &FolderColors {
        &self.colors
    }

    pub fn collapsed_folders(&self) -> Vec<String> {
        self.collapsed.iter().cloned().collect()
    }

    /// Re-reads the tree on the background executor; the last one stays on screen meanwhile.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        self.reload_examples(cx);
        self.reload_git_marks(cx);
        self.load_generation += 1;
        let generation = self.load_generation;
        let task = cx.background_spawn(async move { (ws.tree(), FolderColors::load(&ws)) });
        cx.spawn(async move |this, cx| {
            let (result, colors) = task.await;
            this.update(cx, |this, cx| {
                if this.load_generation != generation {
                    return;
                }
                this.loaded = true;
                this.colors = colors;
                match result {
                    Ok(tree) => {
                        this.tree = tree;
                        this.error = None;
                    }
                    Err(err) => this.error = Some(format!("{err:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Off the UI thread; the last answer to arrive counts.
    fn reload_git_marks(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let task = cx.background_spawn(async move { read_workspace_marks(&ws) });
        cx.spawn(async move |this, cx| {
            let (marks, repository) = task.await;
            this.update(cx, |this, cx| {
                if this.git != marks || this.repository != repository {
                    (this.git, this.repository) = (marks, repository);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn set_active_request(&mut self, path: Option<ItemPath>, cx: &mut Context<Self>) {
        if self.active != path {
            // The cursor follows only when it was on the previous active request.
            let previous = self.active.take().map(|p| (p, false));
            if self.selected.is_none() || self.selected == previous {
                self.selected = path.clone().map(|p| (p, false)).or(self.selected.take());
            }
            self.active = path;
            self.examples.clear();
            self.reload_examples(cx);
            cx.notify();
        }
    }

    /// Moves the cursor to an item and unfolds the folders above it.
    pub fn select(&mut self, path: ItemPath, is_folder: bool, cx: &mut Context<Self>) {
        let mut parent = path.parent();
        let mut unfolded = false;
        while let Some(folder) = parent {
            unfolded |= self.collapsed.remove(folder.as_str());
            parent = folder.parent();
        }
        self.selected = Some((path, is_folder));
        if unfolded {
            cx.emit(TreeEvent::ExpandChanged);
        }
        cx.notify();
    }

    /// "Reveal in tree": back to the collections with the cursor on `path`.
    pub fn reveal_request(&mut self, path: ItemPath, cx: &mut Context<Self>) {
        self.view = SideView::Collections;
        self.select(path.clone(), false, cx);
        // After `select`, which unfolds the folders above it.
        let rows = self.rows(cx);
        if let Some(index) = rows.iter().position(|row| row.path == path && !row.is_folder) {
            self.scroll_to_row(&rows, index);
        }
    }

    fn toggle_folder(&mut self, path: &ItemPath, cx: &mut Context<Self>) {
        if !self.collapsed.remove(path.as_str()) {
            self.collapsed.insert(path.as_str().to_string());
        }
        cx.emit(TreeEvent::ExpandChanged);
        cx.notify();
    }

    /// Folded folders keep their state under their new path.
    pub(super) fn move_fold_state(&mut self, from: &ItemPath, to: &ItemPath) {
        self.collapsed = std::mem::take(&mut self.collapsed)
            .into_iter()
            .map(|key| ItemPath::parse(&key).ok().and_then(|p| retarget(&p, from, to, true)).map_or(key, |p| p.as_str().to_string()))
            .collect();
    }
}
