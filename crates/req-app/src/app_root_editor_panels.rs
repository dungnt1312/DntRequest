//! `AppRoot` side of the panels: making one, following what its workbench reports, remembering it in the prefs,
//! and choosing another project for it.

use crate::app_root::AppRoot;
use crate::app_root_tab_moves::TabDestination;
use crate::app_root_workspaces::move_panel_to;
use crate::editor_panels::EditorPanel;
use crate::open_projects::root_for;
use crate::saved_editor_panels::{SavedEditorPanel, mirror_focused, saved_panels_of};
use crate::ui::ui_toast::{self, Toast};
use crate::workbench::{Workbench, WorkbenchEvent, WorkbenchState};
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::project_ref::{ProjectKey, ProjectRef};
use req_core::workspace_store::Workspace;
use std::path::{Path, PathBuf};

fn state_of(panel: &SavedEditorPanel) -> WorkbenchState {
    let project = panel.project.clone();
    WorkbenchState {
        environments: project.environments,
        open_tabs: project.open_tabs,
        active_tab: project.active_tab,
        collapsed_folders: project.collapsed_folders,
        request_share: panel.request_share,
        side_by_side: panel.side_by_side,
        last_save_folder: project.last_save_folder,
    }
}

impl AppRoot {
    /// The workbench of the focused panel: what shortcuts, the sidebar and the header are about.
    pub(crate) fn workbench(&self) -> &Entity<Workbench> {
        &self.panels.focused().workbench
    }

    /// A panel as it was saved. `others`: the other panels with the same project; `None` = it restores nothing unsaved.
    pub(crate) fn open_panel(saved: &SavedEditorPanel, others: Option<&[EditorPanelId]>, window: &mut Window, cx: &mut Context<Self>) -> EditorPanel {
        let (id, dir) = (saved.id, PathBuf::from(&saved.project.dir));
        let workbench = cx.new(|cx| Workbench::new(id, others, dir, state_of(saved), window, cx));
        let focus = workbench.read(cx).focus.clone();
        let subs = [
            // By Tab, or because it asks something.
            cx.on_focus_in(&focus, window, move |root, window, cx| root.focus_panel(id, window, cx)),
            // The sidebar and the header are drawn by this view from the workbench.
            cx.observe_in(&workbench, window, move |root, workbench, window, cx| {
                if root.panels.focused_id() == id {
                    root.follow_workbench(window, cx);
                    let workspace = workbench.read(cx).workspace();
                    root.quick_open.update(cx, |q, cx| q.refresh_if_stale(workspace, cx));
                }
                cx.notify();
            }),
            cx.subscribe_in(&workbench, window, move |root, _, event: &WorkbenchEvent, window, cx| root.on_workbench_event(id, event, window, cx)),
        ];
        let (seen_active_tab, seen_opens) = (workbench.read(cx).active, workbench.read(cx).opens);
        EditorPanel { id, workbench, seen_active_tab, seen_opens, _subs: subs }
    }

    fn workspace_of_panel(&self, id: EditorPanelId, cx: &App) -> Option<Workspace> {
        self.panels.get(id)?.workbench.read(cx).workspace()
    }

    /// The workbench that shows `project`: the focused one if it does.
    pub(crate) fn workbench_of(&self, project: &ProjectKey, cx: &App) -> Option<Entity<Workbench>> {
        let shows_it = |panel: &&EditorPanel| panel.workbench.read(cx).workspace().is_some_and(|ws| ProjectKey::of(&ws) == *project);
        let focused = Some(self.panels.focused()).filter(shows_it);
        focused.or_else(|| self.panels.iter().find(shows_it)).map(|panel| panel.workbench.clone())
    }

    /// The same, with the focus, after showing the project in the focused panel when none has it. `None` = that was refused, and the user
    /// was told why.
    pub(crate) fn go_to_project(&mut self, project: &ProjectRef, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Workbench>> {
        if self.workbench_of(&project.key(), cx).is_none() {
            self.switch_project(self.panels.focused_id(), &project.root, window, cx);
        }
        let workbench = self.workbench_of(&project.key(), cx)?;
        self.focus_workbench(&workbench, window, cx);
        Some(workbench)
    }

    fn on_workbench_event(&mut self, id: EditorPanelId, event: &WorkbenchEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            WorkbenchEvent::StateChanged => {
                self.remember_panel(id, cx);
                self.share_workspace_with_mcp(cx);
            }
            WorkbenchEvent::ChooseProject(position) => self.open_project_menu(id, *position, window, cx),
            WorkbenchEvent::ShowSidebar => self.show_sidebar(window, cx),
            WorkbenchEvent::ShowRun(run) => {
                self.open_monitor_on(self.workspace_of_panel(id, cx), window, cx);
                self.monitor.update(cx, |monitor, cx| monitor.show_run(run.clone(), cx));
            }
            WorkbenchEvent::ShowSend(send) => {
                self.open_monitor_on(self.workspace_of_panel(id, cx), window, cx);
                self.monitor.update(cx, |monitor, cx| monitor.show_send(send.clone(), window, cx));
            }
            WorkbenchEvent::ChartValue { request, path } => {
                self.open_monitor_on(self.workspace_of_panel(id, cx), window, cx);
                self.monitor.update(cx, |monitor, cx| monitor.chart_value(request.clone(), path.clone(), window, cx));
            }
            WorkbenchEvent::QuitConfirmed => {
                if self.may_quit(Some(id), window, cx) {
                    self.finish_quit(cx);
                }
            }
            WorkbenchEvent::Split(axis) => self.split_panel(id, *axis, false, window, cx),
            WorkbenchEvent::OpenTabMenu { tab, position } => self.open_tab_menu(id, *tab, *position, window, cx),
            WorkbenchEvent::MoveTab { tab, to } => self.move_tab_as_chosen(id, *tab, *to, window, cx),
            WorkbenchEvent::TabDropped { drag, index } => self.move_tab(drag.panel, drag.id, TabDestination::Panel { id, index: *index }, window, cx),
            WorkbenchEvent::LastTabClosed | WorkbenchEvent::ClosePanel => {
                // Something may have been opened in it since.
                if self.panels.get(id).is_some_and(|panel| panel.workbench.read(cx).is_empty()) {
                    self.close_panel(id, window, cx);
                }
            }
            WorkbenchEvent::ProjectItems(change) => self.tell_siblings(id, change, window, cx),
            WorkbenchEvent::OpenSingleTab(tab) => self.open_single_tab(id, tab, window, cx),
            WorkbenchEvent::OpenSettings(folder, part) => self.open_settings_at(id, folder, *part, window, cx),
            WorkbenchEvent::QuickAction(action) => {
                if !self.prefs.chat_open {
                    self.toggle_chat(window, cx);
                }
                self.chat.update(cx, |chat, cx| chat.quick_action(*action, window, cx));
            }
            WorkbenchEvent::AskAi(text) => {
                if !self.prefs.chat_open {
                    self.toggle_chat(window, cx);
                }
                self.chat.update(cx, |chat, cx| chat.ask_about(text, window, cx));
            }
        }
    }

    /// What is open in the panel goes into the prefs.
    pub(crate) fn remember_panel(&mut self, id: EditorPanelId, cx: &App) {
        let Some(panel) = self.panels.get(id) else { return };
        let state = panel.workbench.read(cx).state(cx);
        let mut saved = saved_panels_of(&self.prefs);
        let Some(panel) = saved.get_mut(id) else { return };
        panel.request_share = state.request_share;
        panel.side_by_side = state.side_by_side;
        let project = &mut panel.project;
        project.environments = state.environments;
        project.open_tabs = state.open_tabs;
        Self::remember_recent(&mut project.recent_requests, state.active_tab.as_deref());
        project.active_tab = state.active_tab;
        project.collapsed_folders = state.collapsed_folders;
        project.last_save_folder = state.last_save_folder;
        mirror_focused(&mut self.prefs, saved);
        self.save_prefs();
    }

    /// The environments a panel settled on while it opened, before anyone listened to it. Not its tabs: some may be
    /// missing only because the folder cannot be reached right now.
    pub(crate) fn remember_environments(&mut self, id: EditorPanelId, cx: &App) {
        let Some(environments) = self.panels.get(id).map(|panel| panel.workbench.read(cx).state(cx).environments) else { return };
        let mut saved = saved_panels_of(&self.prefs);
        let Some(panel) = saved.get_mut(id).filter(|panel| panel.project.environments != environments) else { return };
        panel.project.environments = environments;
        mirror_focused(&mut self.prefs, saved);
        self.save_prefs();
    }

    /// Shows the project in `dir` in panel `id`; the other panels stay as they are.
    pub(crate) fn switch_project(&mut self, id: EditorPanelId, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let dir = root_for(dir, cx);
        let Some(current) = saved_panels_of(&self.prefs).get_mut(id).map(|panel| root_for(Path::new(&panel.project.dir), cx)) else { return };
        if dir == current {
            return;
        }
        if let Err(err) = self.ready_to_leave(id, &dir, cx) {
            return ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        self.close_monitor(window, cx);
        self.close_approvals(window, cx);
        self.overlay = None;
        let Some(saved) = move_panel_to(&mut self.prefs, id, &dir) else { return };
        self.save_prefs();
        // Lists built from the old folder count as out of date.
        req_core::workspace_store::note_external_change();
        let others = saved_panels_of(&self.prefs).same_project(id);
        let panel = Self::open_panel(&saved, Some(&others), window, cx);
        self.panels.replace(panel);
        self.remember_environments(id, cx);
        self.focus_moved(cx);
        self.share_workspace_with_mcp(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn ready_to_leave(&mut self, id: EditorPanelId, dir: &Path, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(dir.is_dir(), "The folder {} does not exist", dir.display());
        anyhow::ensure!(dir.parent().is_some(), "Choose a folder, not a whole drive");
        self.ready_to_give_up(id, cx)
    }

    /// Before panel `id` lets go of its project: nothing of it may be lost, or go on with nobody watching.
    pub(crate) fn ready_to_give_up(&mut self, id: EditorPanelId, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(panel) = self.panels.get(id) else { return Ok(()) };
        let project_of = |panel: &EditorPanel| panel.workbench.read(cx).workspace().as_ref().map(ProjectKey::of);
        let project = project_of(panel);
        let is_last = !self.panels.iter().any(|other| other.id != id && project_of(other) == project);
        let chat = self.chat.read(cx);
        anyhow::ensure!(!(is_last && chat.busy && chat.project_key() == project), "The AI assistant is still working in this project. Stop it first.");
        panel.workbench.update(cx, |workbench, cx| workbench.prepare_to_leave(cx))
    }
}