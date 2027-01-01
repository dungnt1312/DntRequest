//! How the workbench of a panel starts: opens its folder, its tabs of the last run and what was left unsaved.

use super::{PanelPlace, TreePanel, Workbench, WorkbenchState, draft_persistence, split_layout, tree_events};
use crate::open_projects;
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;
use std::collections::HashMap;

impl Workbench {
    /// The workbench of panel `panel`. `others`: the other panels that show the same folder; what is unsaved and belongs
    /// to none of them is restored here. `None` = restore nothing.
    pub fn new(panel: EditorPanelId, others: Option<&[EditorPanelId]>, dir: std::path::PathBuf, state: WorkbenchState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dir = open_projects::root_for(&dir, cx);
        let (workspace, workspace_error) = match Workspace::open(&dir) {
            Ok(ws) => (Some(ws), None),
            Err(err) => (None, Some(format!("Couldn't open folder {}: {err:#}", dir.display()))),
        };
        // Once per project and start, however many panels show it.
        let first_time = workspace.is_some() && open_projects::note_opened(&dir, cx);
        if let Some(ws) = workspace.clone().filter(|_| first_time) {
            tree_events::prune_old_trash(ws, cx);
        }
        let tree_panel = cx.new(|cx| TreePanel::new(workspace.clone(), workspace_error, &state.collapsed_folders, window, cx));
        let subs = [
            cx.subscribe_in(&tree_panel, window, Self::on_tree_event),
            // The tree highlights the request of the active tab.
            cx.observe_self(|this, cx| {
                let active = this.active_tab().and_then(|t| t.path.clone());
                this.tree_panel.update(cx, |tree, cx| tree.set_active_request(active, cx));
            }),
        ];
        let drafts = draft_persistence::Drafts::open(workspace.as_ref(), panel);
        let mut this = Self {
            workspace,
            dir,
            tree_panel,
            tabs: Vec::new(),
            active: None,
            opens: 0,
            settings_tabs: Vec::new(),
            env_choice: state.environments.clone(),
            env_view: Default::default(),
            env_menu_open: false,
            project_menu_open: false,
            method_menu_open: false,
            modal: None,
            seen_changes: req_core::workspace_store::change_counter(),
            focus: cx.focus_handle(),
            deleted_tabs: HashMap::new(),
            closed: Default::default(),
            find_return: None,
            tab_scroll: ScrollHandle::new(),
            tab_menu: None,
            vars: Default::default(),
            hover: None,
            suggest: None,
            split: split_layout::Split::new(state.request_share, state.side_by_side),
            snippet_language: req_core::code_snippet::SnippetLanguage::CurlBash,
            oauth: None,
            drafts,
            last_save_folder: state.last_save_folder.clone(),
            place: PanelPlace::Only,
            size: (0., 0.),
            window_title: String::new(),
            _subs: subs,
        };
        this.reload_lists(cx);
        for path in &state.open_tabs {
            // A file gone since the last run is skipped without a complaint.
            if let Ok(path) = ItemPath::parse(path)
                && this.workspace.as_ref().is_some_and(|ws| ws.exists(&path))
            {
                this.open_request(&path, false, window, cx);
            }
        }
        if let Some(active) = state.active_tab.as_deref() {
            this.active = this.tabs.iter().find(|t| t.path.as_ref().is_some_and(|p| p.as_str() == active)).map(|t| t.id).or(this.active);
        }
        if let Some(others) = others {
            this.restore_drafts(others, window, cx);
        }
        this.refresh_environment(cx);
        this.watch_workspace_changes(window, cx);
        if first_time {
            this.migrate_environments(cx);
        }
        this.run_dev_start_hooks(window, cx);
        this
    }
}
