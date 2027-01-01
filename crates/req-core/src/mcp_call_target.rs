//! Which open project a call of an MCP agent is about, and what its panels say about environments. The user
//! clicks elsewhere while an agent works, so the focused panel decides nothing here: what is not unambiguous has to
//! be named by the call, and is refused otherwise, before anybody is asked. Names of folders are text from
//! disk: they reach the agent as one clean line, without the secrets of their projects.

use crate::agent_environment_choice::{AgentEnvironments, PanelEnvironment, unnamed_environment};
use crate::api_tool_list_projects::LIST_PROJECTS;
use crate::api_tool_registry::ToolContext;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::name_match::{fold, same_name};
use crate::project_ref::{ProjectKey, ProjectRef};
use crate::shown_text::one_line;
use crate::workspace_store::Workspace;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::fmt;
use std::path::{Path, PathBuf};

const PROJECT: &str = "project";
const MAX_LABEL_CHARS: usize = 80;
const NO_ENVIRONMENT: &str = "no environment";

/// One open project as the server may use it.
#[derive(Clone, Debug)]
pub struct OpenProjectForAgents {
    /// The folder's name; "shop (work)" when another project has the same.
    pub label: String,
    pub workspace: Workspace,
    /// What each panel that shows it says.
    pub panels: Vec<AgentEnvironments>,
}

impl OpenProjectForAgents {
    /// What a call in this project goes by, as it is now.
    pub fn environments(&self) -> AgentEnvironments {
        merged_environments(&self.workspace, &self.panels)
    }
}

fn label_of(root: &Path, parents: usize) -> String {
    let clean = |text: &str| one_line(text, MAX_LABEL_CHARS);
    let mut names = root.components().rev().map(|part| part.as_os_str().to_string_lossy().into_owned());
    let name = names.next().map(|name| clean(&name)).filter(|name| !name.is_empty()).unwrap_or_else(|| "(folder without a name)".into());
    let mut above: Vec<String> = names.take(parents).collect();
    above.reverse();
    if above.is_empty() { name } else { format!("{name} ({})", clean(&above.join("/"))) }
}

/// What agents and the user call each project, in the order of `roots`: as many parent folders are added as it
/// takes to tell equal names apart. Give every project opened in this run of the app: then a name that has meant
/// one project does not mean another one after that is closed.
pub fn project_labels(roots: &[PathBuf]) -> Vec<String> {
    let deepest = roots.iter().map(|root| root.components().count()).max().unwrap_or(0);
    let mut parents = vec![0; roots.len()];
    loop {
        let labels: Vec<String> = roots.iter().zip(&parents).map(|(root, parents)| label_of(root, *parents)).collect();
        let doubles: Vec<usize> = (0..labels.len()).filter(|&i| (0..labels.len()).any(|k| k != i && same_name(&labels[i], &labels[k]))).collect();
        if doubles.is_empty() || doubles.iter().all(|&i| parents[i] >= deepest) {
            return labels;
        }
        doubles.into_iter().for_each(|i| parents[i] += 1);
    }
}

/// The projects of the panels, each once. `known`: the roots of all projects opened in this run.
pub fn open_projects_for_agents(panels: impl IntoIterator<Item = (Workspace, AgentEnvironments)>, known: &[PathBuf]) -> Vec<OpenProjectForAgents> {
    let mut open: Vec<OpenProjectForAgents> = Vec::new();
    for (workspace, environments) in panels {
        let key = ProjectKey::of(&workspace);
        match open.iter_mut().find(|project| ProjectKey::of(&project.workspace) == key) {
            Some(project) => project.panels.push(environments),
            None => open.push(OpenProjectForAgents { label: String::new(), workspace, panels: vec![environments] }),
        }
    }
    let mut roots: Vec<PathBuf> = open.iter().map(|project| project.workspace.root().to_path_buf()).collect();
    for root in known {
        if !roots.iter().any(|known| ProjectKey::of_dir(known) == ProjectKey::of_dir(root)) {
            roots.push(root.clone());
        }
    }
    open.iter_mut().zip(project_labels(&roots)).for_each(|(project, label)| project.label = label);
    open
}

/// `project` as a question shows it. A name that had to be masked stays as it is.
pub fn with_label(project: &mut ProjectRef, known: &[PathBuf]) {
    let Some(at) = known.iter().position(|root| ProjectKey::of_dir(root) == project.key()) else { return };
    if ProjectRef::of_root(&project.root).name == project.name {
        project.name = project_labels(known).swap_remove(at);
    }
}

/// Panels that agree on a collection stay as they are, different ones become `Ambiguous`; "No environment" is a
/// choice too. A panel that never showed the collection goes by its default, so that counts for it. When the
/// default cannot be read, nobody knows whether they agree.
pub fn merged_environments(ws: &Workspace, panels: &[AgentEnvironments]) -> AgentEnvironments {
    let [first, others @ ..] = panels else { return AgentEnvironments::default() };
    if others.is_empty() {
        return first.clone();
    }
    let mut merged = AgentEnvironments::default();
    let collections: std::collections::BTreeSet<&str> = panels.iter().flat_map(AgentEnvironments::collections).collect();
    for collection in collections {
        let default = || match unnamed_environment(ws, &AgentEnvironments::default(), collection) {
            Ok(Some(name)) => PanelEnvironment::Chosen(name),
            Ok(None) => PanelEnvironment::NoneChosen,
            Err(_) => PanelEnvironment::Ambiguous(vec!["the default one, which could not be read".into()]),
        };
        let choices = panels.iter().map(|panel| panel.get(collection).cloned().unwrap_or_else(default));
        if let Some(choice) = choices.reduce(both) {
            merged.set(collection, choice);
        }
    }
    merged
}

pub(crate) fn both(a: PanelEnvironment, b: PanelEnvironment) -> PanelEnvironment {
    let same = match (&a, &b) {
        (PanelEnvironment::Chosen(a), PanelEnvironment::Chosen(b)) => same_name(a, b),
        (PanelEnvironment::NoneChosen, PanelEnvironment::NoneChosen) => true,
        _ => false,
    };
    if same {
        return a;
    }
    let mut names: Vec<String> = Vec::new();
    for name in names_of(a).into_iter().chain(names_of(b)) {
        if !names.iter().any(|known| same_name(known, &name)) {
            names.push(name);
        }
    }
    PanelEnvironment::Ambiguous(names)
}

fn names_of(choice: PanelEnvironment) -> Vec<String> {
    match choice {
        PanelEnvironment::Chosen(name) => vec![name],
        PanelEnvironment::NoneChosen => vec![NO_ENVIRONMENT.into()],
        PanelEnvironment::Ambiguous(names) => names,
    }
}

/// The labels as an agent may read them. A folder can be named after a secret; without the secrets nobody can
/// tell, and then the name is kept back.
pub(crate) fn labels_for_agents(open: &[OpenProjectForAgents]) -> Vec<Option<String>> {
    let secrets: Vec<_> = open.iter().map(|project| workspace_secrets(&project.workspace).ok()).collect();
    let label = |(project, own): (&OpenProjectForAgents, &Option<_>)| own.as_ref().map(|_| secrets.iter().flatten().fold(project.label.clone(), |label, secrets| secrets.mask(&label)));
    open.iter().zip(&secrets).map(label).collect()
}

fn listed(open: &[OpenProjectForAgents]) -> String {
    let text = |label: Option<String>| label.map_or_else(|| "one whose name is not shown, since its secrets could not be read".to_string(), |label| format!("\"{label}\""));
    labels_for_agents(open).into_iter().map(text).collect::<Vec<_>>().join(", ")
}

/// The refusal of a call that names none of several open projects.
#[derive(Debug)]
struct SeveralProjects {
    listed: String,
    /// The label of one of them.
    first: String,
}

impl std::error::Error for SeveralProjects {}

impl fmt::Display for SeveralProjects {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "several projects are open: name one in the \"project\" argument ({}). Nothing was done.", self.listed)
    }
}

/// `named` must be one label (the case of ASCII letters does not matter); without it there must be exactly one
/// project.
pub fn chosen_project<'a>(open: &'a [OpenProjectForAgents], named: Option<&str>) -> Result<&'a OpenProjectForAgents> {
    if open.is_empty() {
        bail!("no project is open in DntRequest; the user has to open one");
    }
    let Some(named) = named else {
        let [only] = open else { bail!(SeveralProjects { listed: listed(open), first: open[0].label.clone() }) };
        return Ok(only);
    };
    let mut found = open.iter().filter(|project| fold(&project.label) == fold(named.trim()));
    match (found.next(), found.next()) {
        (Some(project), None) => Ok(project),
        // What was asked for is not repeated: it is nobody's text yet.
        _ => bail!("no open project has the name in the \"project\" argument. Open: {}. Nothing was done.", listed(open)),
    }
}

/// The context of a call of `tool` that names this project, or none. `list_projects` alone does without a name while several
/// are open, since it tells the names: it runs in one of them, under the same permissions, and says that it is about none.
pub(crate) fn context_of_call(context: &dyn Fn(Option<&str>) -> Result<ToolContext>, tool: &str, named: Option<&str>) -> Result<ToolContext> {
    match context(named) {
        Err(error) if tool == LIST_PROJECTS => {
            let several = error.downcast::<SeveralProjects>()?;
            let mut ctx = context(Some(&several.first))?;
            ctx.agent.names_no_project = true;
            Ok(ctx)
        }
        made => made,
    }
}

/// Takes `project` out of the arguments, so tools, questions and logs see what they always saw.
pub(crate) fn take_project(arguments: &mut Value) -> Result<Option<String>> {
    match arguments.as_object_mut().and_then(|arguments| arguments.remove(PROJECT)) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => Ok(Some(name).filter(|name| !name.trim().is_empty())),
        Some(_) => Err(anyhow!("argument \"project\" must be a string")),
    }
}

/// The schema of a tool as the server lists it, with the argument that `take_project` takes out.
pub(crate) fn with_project_argument(mut schema: Value) -> Value {
    schema["properties"][PROJECT] = json!({"type": "string", "description": "Open project to work in; needed when several are open"});
    schema
}