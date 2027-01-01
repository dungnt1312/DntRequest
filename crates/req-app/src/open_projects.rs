//! The project folders opened in this run of the app, as a GPUI global. A folder has one spelling for the whole
//! run: what `req_core` keeps for a project (values to mask, locked agents) is found by its exact root, so the
//! same folder under another spelling would lose it. Entries stay when a project is closed, as those values do.
//!
//! `sync` keeps what runs per project in step with what the panels show: schedules, waiting questions.

use crate::editor_panels::EditorPanels;
use gpui_kit::{App, Global};
use req_core::mcp_call_target::with_label;
use req_core::project_ref::{ProjectKey, ProjectRef};
use req_core::workspace_store::Workspace;
use std::path::{Path, PathBuf};

/// A project that at least one panel shows.
#[derive(Clone)]
pub(crate) struct OpenProject {
    pub project: ProjectRef,
    pub workspace: Workspace,
    /// What the user and agents call it (`label_of`).
    pub label: String,
}

impl OpenProject {
    pub fn key(&self) -> ProjectKey {
        self.project.key()
    }
}

#[derive(Default)]
struct OpenProjects {
    roots: Vec<PathBuf>,
    open: Vec<OpenProject>,
}

/// Each project once, in the order of the panels. `known`: the roots of all projects opened in this run.
fn projects_of(workspaces: impl Iterator<Item = Workspace>, known: &[PathBuf]) -> Vec<OpenProject> {
    let mut open: Vec<OpenProject> = Vec::new();
    for workspace in workspaces {
        let project = ProjectRef::of(&workspace);
        if !open.iter().any(|known| known.key() == project.key()) {
            open.push(OpenProject { label: label_in(known, &project.key()), project, workspace });
        }
    }
    open
}

/// The one source of names: the same `project_labels` as in questions and in what MCP agents call a project.
fn label_in(known: &[PathBuf], project: &ProjectKey) -> String {
    let Some(root) = known.iter().find(|root| ProjectKey::of_dir(root) == *project) else { return project.folder_name().to_string() };
    let mut shown = ProjectRef::of_root(root);
    with_label(&mut shown, known);
    shown.name
}

/// Those of `before` that are not in `now`.
fn left(before: &[OpenProject], now: &[OpenProject]) -> Vec<ProjectKey> {
    before.iter().map(OpenProject::key).filter(|key| !now.iter().any(|one| one.key() == *key)).collect()
}

/// Call after a panel was opened, closed or given another project. Which panel has the focus plays no part, and with the
/// same projects as before nothing starts or stops.
pub(crate) fn sync(panels: &EditorPanels, cx: &mut App) {
    let now = projects_of(panels.iter().filter_map(|panel| panel.workbench.read(cx).workspace()), &known_roots(cx));
    let open = cx.default_global::<OpenProjects>();
    let gone = left(&open.open, &now);
    let same = gone.is_empty() && open.open.len() == now.len();
    open.open = now.clone();
    if same {
        return;
    }
    // Nobody is there any more to decide about them.
    crate::send_question_queue::entity(cx).update(cx, |prompts, cx| gone.iter().for_each(|project| prompts.deny_project(project, cx)));
    crate::schedule_service::sync(now.into_iter().map(|one| one.workspace).collect(), cx);
}

pub(crate) fn list(cx: &App) -> Vec<OpenProject> {
    cx.try_global::<OpenProjects>().map(|open| open.open.clone()).unwrap_or_default()
}

pub(crate) fn find(project: &ProjectKey, cx: &App) -> Option<OpenProject> {
    cx.try_global::<OpenProjects>()?.open.iter().find(|one| one.key() == *project).cloned()
}

/// What everybody calls the project, open or not: "shop (work)" when another shop was opened in this run too.
pub(crate) fn label_of(project: &ProjectKey, cx: &App) -> String {
    cx.try_global::<OpenProjects>().map_or_else(|| project.folder_name().to_string(), |open| label_in(&open.roots, project))
}

/// The label where it says something: not when the project is the only one that is open.
pub(crate) fn label_if_several(project: &ProjectKey, cx: &App) -> Option<String> {
    let open = list(cx);
    (open.len() != 1 || open[0].key() != *project).then(|| label_of(project, cx))
}

impl Global for OpenProjects {}

/// What the UI calls the project in `dir`.
pub(crate) fn project_name(dir: &Path) -> String {
    dir.file_name().map_or_else(|| dir.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// Also through a link or a name with other letters that Windows takes for the same.
fn same_folder(a: &Path, b: &Path) -> bool {
    ProjectKey::of_dir(a) == ProjectKey::of_dir(b) || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

impl OpenProjects {
    fn root_for(&self, dir: &Path) -> PathBuf {
        self.roots.iter().find(|root| same_folder(root, dir)).cloned().unwrap_or_else(|| dir.to_path_buf())
    }

    /// True the first time in this run.
    fn note(&mut self, root: &Path) -> bool {
        let is_new = !self.roots.iter().any(|known| known == root);
        if is_new {
            self.roots.push(root.to_path_buf());
        }
        is_new
    }
}

/// Every project opened in this run, also those closed since.
pub(crate) fn known_roots(cx: &App) -> Vec<PathBuf> {
    cx.try_global::<OpenProjects>().map(|open| open.roots.clone()).unwrap_or_default()
}

/// `dir` in the spelling it was opened with before.
pub(crate) fn root_for(dir: &Path, cx: &App) -> PathBuf {
    cx.try_global::<OpenProjects>().map_or_else(|| dir.to_path_buf(), |open| open.root_for(dir))
}

/// Remembers a root made by `root_for`. True the first time: what is done once per project and start is due.
pub(crate) fn note_opened(root: &Path, cx: &mut App) -> bool {
    cx.default_global::<OpenProjects>().note(root)
}

#[cfg(test)]
mod tests {
    use super::{OpenProject, OpenProjects, label_in, left, projects_of};
    use req_core::mcp_call_target::open_projects_for_agents;
    use req_core::project_ref::ProjectKey;
    use req_core::workspace_store::Workspace;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_project_is_open_until_its_last_panel_leaves() {
        let dir = std::env::temp_dir().join(format!("req-open-list-{}", std::process::id()));
        let [shop, other, billing] = ["a/shop", "b/Shop", "billing"].map(|name| Workspace::open(dir.join(name)).unwrap());
        let known = [&shop, &other, &billing].map(|ws| ws.root().to_path_buf());
        let projects_of = |shown: Vec<Workspace>, known: &[PathBuf]| projects_of(shown.into_iter(), known);
        let keys = |open: &[OpenProject]| open.iter().map(OpenProject::key).collect::<Vec<_>>();
        let both = projects_of(vec![shop.clone(), billing.clone(), shop.clone()], &[known[0].clone(), known[2].clone()]);
        assert_eq!(keys(&both), [ProjectKey::of(&shop), ProjectKey::of(&billing)]);
        assert_eq!(both.iter().map(|one| one.label.as_str()).collect::<Vec<_>>(), ["shop", "billing"]);
        // One of the two panels leaves, the panels change places, then the last one leaves.
        assert!(left(&both, &projects_of(vec![billing.clone(), shop.clone()], &known)).is_empty());
        assert_eq!(left(&both, &projects_of(vec![billing], &known)), [ProjectKey::of(&shop)]);
        // Equal names are told apart, also after one of them was closed, and the way MCP agents are told.
        let labels = |open: &[OpenProject]| open.iter().map(|one| one.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&projects_of(vec![shop.clone(), other.clone()], &known)), ["shop (a)", "Shop (b)"]);
        assert_eq!(labels(&projects_of(vec![other.clone()], &known)), ["Shop (b)"]);
        assert_eq!(label_in(&known, &ProjectKey::of(&shop)), "shop (a)");
        let for_agents = open_projects_for_agents([(other, Default::default()), (shop, Default::default())], &known);
        assert_eq!(for_agents.iter().map(|one| one.label.as_str()).collect::<Vec<_>>(), ["Shop (b)", "shop (a)"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_folder_has_one_spelling() {
        let dir = std::env::temp_dir().join(format!("req-open-projects-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Shop")).unwrap();
        let shop = dir.join("Shop");
        let mut open = OpenProjects::default();
        assert_eq!(open.root_for(&shop), shop);
        assert!(open.note(&shop) && !open.note(&shop));
        let spelled = |text: String| PathBuf::from(text);
        let text = shop.to_string_lossy().into_owned();
        for other in [spelled(text.to_uppercase()), spelled(format!("{text}\\")), spelled(text.replace('\\', "/")), dir.join("x").join("..").join("Shop"), shop.canonicalize().unwrap()] {
            assert_eq!(open.root_for(&other), shop, "{}", other.display());
        }
        assert_eq!(open.root_for(&dir), dir);
        // A folder that is gone is still known by its name.
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(open.root_for(Path::new(&text.to_lowercase())), shop);
    }
}