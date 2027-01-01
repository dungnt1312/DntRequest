//! Which project Monitor is about: one of the open ones, or all of the log. It starts with the project of the panel
//! Monitor was opened from and stays on what is chosen here, also when another panel gets the focus. A row keeps its own
//! project: what is done from it (send again, open, undo) happens there and nowhere else.

use super::MonitorView;
use super::log_filters::{Choice, FilterMenu};
use crate::open_projects;
use gpui_kit::*;
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::{TreeNode, Workspace};

/// Said of a row that has no project; it is shown under each of them.
pub(crate) const NO_PROJECT: &str = "from before projects were recorded";

const ALL: &str = "All projects";

/// Of a refused call that did not say which open project it is about.
pub(crate) const PROJECT_NOT_NAMED: &str = "no open project was named";

/// What a row says about its project: that it is unknown, or, in a list of all projects, which one it is.
pub(super) fn project_note(project: Option<&ProjectKey>, all: bool, cx: &App) -> Option<String> {
    match project {
        None => Some(NO_PROJECT.to_string()),
        Some(project) => all.then(|| open_projects::label_of(project, cx)),
    }
}

/// Top folders, for the collection filter.
fn collections_of(ws: &Workspace) -> Vec<String> {
    let folder = |node| match node {
        TreeNode::Folder { path, .. } => Some(path.name().to_string()),
        TreeNode::Request { .. } => None,
    };
    ws.tree().unwrap_or_default().into_iter().filter_map(folder).collect()
}

impl MonitorView {
    /// `None` = every project.
    pub(super) fn project(&self) -> Option<ProjectKey> {
        self.workspace.as_ref().map(ProjectKey::of)
    }

    /// What was read about another project leaves the screen at once. The caller reads anew.
    pub(super) fn look_at(&mut self, workspace: Option<Workspace>) {
        self.collections = workspace.as_ref().map(collections_of).unwrap_or_default();
        if self.project() == workspace.as_ref().map(ProjectKey::of) {
            return;
        }
        self.workspace = workspace;
        (self.data, self.rows, self.loaded, self.drawer) = (Default::default(), Vec::new(), false, None);
        (self.filters.collection, self.filters.run_id) = (None, None);
        self.drop_running_read();
    }

    pub(super) fn choose_project(&mut self, workspace: Option<Workspace>, cx: &mut Context<Self>) {
        self.look_at(workspace);
        self.show_tab(cx);
        self.filters_changed(cx);
    }

    pub(super) fn render_project_picker(&self, cx: &mut Context<Self>) -> Div {
        let mut options: Vec<(String, Choice)> = open_projects::list(cx).into_iter().map(|one| (one.label, Choice::Project(Some(one.workspace)))).collect();
        options.push((ALL.to_string(), Choice::Project(None)));
        let shown = self.project().map_or_else(|| ALL.to_string(), |project| open_projects::label_of(&project, cx));
        self.dropdown(FilterMenu::Project, "monitor-project", shown, false, options, cx)
    }
}
