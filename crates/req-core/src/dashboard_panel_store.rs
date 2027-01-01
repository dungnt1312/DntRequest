//! Dashboard panels as files: `<collection>/dashboards/<name>.panel.json`. A panel names a saved
//! request of its collection and an environment (never a value), how often to refresh and what to
//! draw from the response. The `dashboards` folder is reserved: hidden from the tree and out of
//! reach of the item tools.

use crate::app_paths::write_file_atomic;
use crate::dashboard_panel_extract::ExtractRule;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::request_destination::Destination;
use crate::request_model::RequestDoc;
use crate::response_value_rule::ValueRule;
use crate::schedule_approvals::{forget_approval, move_approval};
use crate::schedule_job::JobId;
use crate::value_panel_approvals::{forget_confirmation, move_confirmation, only_confirmed};
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::PathBuf;

pub const DASHBOARDS_DIR: &str = "dashboards";
/// Per request: each is a number every send stores, and one more thing an agent may ask an answer.
pub const MAX_VALUE_PANELS: usize = 20;
pub(crate) const PANEL_SUFFIX: &str = ".panel.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChartKind {
    Stat,
    Line,
    #[default]
    Bar,
    Table,
}

impl ChartKind {
    pub const ALL: [ChartKind; 4] = [ChartKind::Stat, ChartKind::Bar, ChartKind::Line, ChartKind::Table];
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panel {
    pub title: String,
    /// Saved request of the same collection, `collection/folder/name`.
    pub request: String,
    pub environment: Option<String>,
    /// `None` = only on "Refresh now".
    pub refresh_minutes: Option<u32>,
    pub rule: ExtractRule,
    pub chart: ChartKind,
    /// Set = a value panel: it sends nothing, but charts a number of every logged answer of the request
    /// (with `environment` only of those sent with it). `rule` and `refresh_minutes` are then empty.
    /// Left out of the file otherwise, which keeps the approvals of other panels valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_value: Option<ValueRule>,
}

/// Which panel: the collection and the file name without suffix.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PanelRef {
    pub collection: String,
    pub name: String,
}

impl PanelRef {
    pub fn new(collection: &str, name: &str) -> Result<Self> {
        let (collection, name) = (ItemPath::parse(collection)?, ItemPath::parse(name)?);
        ensure!(collection.parent().is_none(), "not a collection name: {collection}");
        ensure!(name.parent().is_none(), "a panel name can't contain /: {name}");
        Ok(Self { collection: collection.as_str().to_string(), name: name.as_str().to_string() })
    }

    /// Key of the panel's samples in the log database.
    pub fn key(&self) -> String {
        format!("{}/{}", self.collection, self.name)
    }
}

/// A title turned into a file name: characters Windows refuses become spaces.
pub fn name_from_title(title: &str) -> String {
    let cleaned: String = title.chars().map(|c| if "<>:\"|?*\\/~".contains(c) || c.is_control() { ' ' } else { c }).collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').chars().take(60).collect::<String>().trim().to_string()
}

fn folder(ws: &Workspace, collection: &str) -> Result<PathBuf> {
    Ok(ws.collection_dir(collection)?.join(DASHBOARDS_DIR))
}

fn file(ws: &Workspace, id: &PanelRef) -> Result<PathBuf> {
    Ok(folder(ws, &id.collection)?.join(format!("{}{PANEL_SUFFIX}", id.name)))
}

fn check(id: &PanelRef, panel: &Panel) -> Result<()> {
    ensure!(!panel.title.trim().is_empty(), "the panel needs a title");
    let request = ItemPath::parse(&panel.request).context("the panel needs a saved request")?;
    ensure!(
        request.parent().is_some() && same_name(request.collection(), &id.collection),
        "the request of a panel must be in its own collection ({})",
        id.collection
    );
    ensure!(panel.refresh_minutes != Some(0), "the refresh interval must be at least 1 minute");
    if let Some(rule) = &panel.response_value {
        ensure!(panel.refresh_minutes.is_none() && panel.rule == ExtractRule::default(), "a value panel reads the responses of sends that happen anyway: it has no refresh interval and no extract rule");
        rule.check()?;
    }
    Ok(())
}

pub fn load_panel(ws: &Workspace, id: &PanelRef) -> Result<Panel> {
    let context = || format!("cannot read panel {}", id.key());
    let text = std::fs::read_to_string(file(ws, id)?).with_context(context)?;
    let panel: Panel = serde_json::from_str(text.trim_start_matches('\u{feff}')).with_context(context)?;
    check(id, &panel).with_context(context)?;
    Ok(panel)
}

/// Creates or replaces the panel. A value panel then waits for the user, unless it takes the same value as
/// before; what the user saves goes through `value_panel_approvals::save_panel_of_user`.
pub fn save_panel(ws: &Workspace, id: &PanelRef, panel: &Panel) -> Result<()> {
    check(id, panel)?;
    if panel.response_value.is_some() {
        let others = value_panels(ws, &ItemPath::parse(&panel.request)?).into_iter().filter(|(other, ..)| !same_name(other, &id.name)).count();
        ensure!(others < MAX_VALUE_PANELS, "a request can have at most {MAX_VALUE_PANELS} value panels");
    }
    let file = file(ws, id)?;
    let text = serde_json::to_string_pretty(panel)?;
    std::fs::create_dir_all(folder(ws, &id.collection)?)
        .and_then(|()| write_file_atomic(&file, text.as_bytes()))
        .with_context(|| format!("cannot save panel {}", id.key()))?;
    bump_change_counter();
    Ok(())
}

pub fn delete_panel(ws: &Workspace, id: &PanelRef) -> Result<()> {
    forget_approval(ws, &JobId::Panel(id.clone()))?;
    forget_confirmation(ws, id)?;
    std::fs::remove_file(file(ws, id)?).with_context(|| format!("cannot delete panel {}", id.key()))?;
    bump_change_counter();
    Ok(())
}

pub fn rename_panel(ws: &Workspace, from: &PanelRef, to: &str) -> Result<PanelRef> {
    let to = PanelRef::new(&from.collection, to)?;
    let (source, target) = (file(ws, from)?, file(ws, &to)?);
    ensure!(source.is_file(), "panel not found: {}", from.key());
    ensure!(same_name(&from.name, &to.name) || !target.exists(), "a panel named \"{}\" already exists", to.name);
    std::fs::rename(source, target).with_context(|| format!("cannot rename panel {}", from.key()))?;
    move_approval(ws, &JobId::Panel(from.clone()), &JobId::Panel(to.clone()))?;
    move_confirmation(ws, from, &to)?;
    bump_change_counter();
    Ok(to)
}

/// A name no panel of the collection uses yet: `name`, `name 2`, ...
pub fn free_panel_name(ws: &Workspace, collection: &str, name: &str) -> Result<PanelRef> {
    for number in 1.. {
        let candidate = if number == 1 { name.to_string() } else { format!("{name} {number}") };
        let id = PanelRef::new(collection, &candidate)?;
        if !file(ws, &id)?.exists() {
            return Ok(id);
        }
    }
    unreachable!("the numbers never run out")
}

/// Names (without suffix) of the files in a collection's dashboards folder that end in `suffix`.
fn panel_names(ws: &Workspace, collection: &str) -> Result<Vec<String>> {
    let dir = folder(ws, collection)?;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", dir.display())),
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok()?.strip_suffix(PANEL_SUFFIX).map(String::from))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    Ok(names)
}

/// The readable value panels of a saved request, by name.
fn value_panels(ws: &Workspace, request: &ItemPath) -> Vec<(String, Panel, ValueRule)> {
    let names = panel_names(ws, request.collection()).unwrap_or_default();
    let read = |name: String| {
        let panel = load_panel(ws, &PanelRef::new(request.collection(), &name).ok()?).ok()?;
        let rule = panel.response_value.clone().filter(|_| same_name(&panel.request, request.as_str()))?;
        Some((name, panel, rule))
    };
    names.into_iter().filter_map(read).collect()
}

/// Those that count for an answer: confirmed by the user and, whatever files a folder holds, no more than
/// `MAX_VALUE_PANELS`. `sent` and `destination` as in `only_confirmed`.
pub(crate) fn value_panels_of(ws: &Workspace, request: &ItemPath, sent: Option<&RequestDoc>, destination: impl Fn(&RequestDoc) -> Destination) -> Vec<(Panel, ValueRule)> {
    only_confirmed(ws, request, sent, destination, value_panels(ws, request)).into_iter().take(MAX_VALUE_PANELS).map(|(_, panel, rule)| (panel, rule)).collect()
}

/// Top folders of the workspace.
pub fn collections(ws: &Workspace) -> Result<Vec<String>> {
    Ok(ws.collection_paths()?.iter().map(ItemPath::to_string).collect())
}

/// Every panel of every collection; a file that cannot be read keeps its reason.
pub fn list_panels(ws: &Workspace) -> Result<Vec<(PanelRef, Result<Panel, String>)>> {
    let mut panels = Vec::new();
    for collection in collections(ws)? {
        for name in panel_names(ws, &collection)? {
            let Ok(id) = PanelRef::new(&collection, &name) else { continue };
            let panel = load_panel(ws, &id).map_err(|e| format!("{e:#}"));
            panels.push((id, panel));
        }
    }
    Ok(panels)
}
