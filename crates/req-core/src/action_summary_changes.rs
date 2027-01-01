//! A change of the workspace (`chat_change`) in words. The chat has it after its tool ran, for an MCP agent it
//! is made beforehand (`action_plan`); both read the same.

use crate::action_summary::{SummaryPlace, SummaryWriter, counted, name_list};
use crate::action_summary_batch::describe_batch;
use crate::action_summary_hooks::hooks;
use crate::action_summary_request::{describe_request, description};
use crate::action_summary_rows::{auth_text, rows};
use crate::chat_change::Change;
use crate::dashboard_panel_store::{DASHBOARDS_DIR, PANEL_SUFFIX, Panel, PanelRef};
use crate::action_summary_addresses::{describe_moved_item, describe_moved_requests};
use crate::action_summary_checks::describe_checks;
use crate::action_summary_environments::{describe_environment_change, describe_new_environment};
use crate::action_summary_variables::describe_variables;
use crate::agent_approval_defaults::{ApprovalPlace, defaults_of};
use crate::folder_settings::{FOLDER_FILE, FolderSettings};
use crate::item_path::ItemPath;
use crate::json_body_text::format_json;
use crate::response_examples_store::{ResponseExample, example_of_rel};
use crate::openapi_import_state::STATE_FILE;
use crate::request_address::{AddressScope, named_origin};
use crate::request_model::RequestDoc;
use crate::response_value_rule::ValueSource;
use crate::scheduled_check_store::CHECKS_FILE;
use crate::text_diff::DiffKind;
use crate::workspace_store::REQUEST_SUFFIX;
use serde::de::DeserializeOwned;

/// More requests than this in one delete are a warning.
const MANY_ITEMS: usize = 10;
const MAX_LISTED: usize = 12;
pub(crate) const IN_TRASH: &str = "goes to the trash and can be restored for 30 days";
const MAX_FILE_LINES: usize = 40;
const MAX_EXAMPLE_LINES: usize = 60;

pub(crate) fn parsed<T: DeserializeOwned>(text: Option<&String>) -> Option<T> {
    serde_json::from_str(text?.trim_start_matches('\u{feff}')).ok()
}

/// "folder shop/admin with 12 requests"
fn item_text(place: SummaryPlace, path: &ItemPath) -> (String, Vec<ItemPath>) {
    if place.ws.item_file(path).is_ok_and(|file| file.is_file()) {
        return (format!("request {path}"), vec![path.clone()]);
    }
    let inside = place.ws.request_paths_in(path).unwrap_or_default();
    let kind = if path.parent().is_none() { "collection" } else { "folder" };
    (format!("{kind} {path} with {}", counted(inside.len(), "request")), inside)
}

fn file(w: &mut SummaryWriter, place: SummaryPlace, rel: &str, before: Option<&String>, after: Option<&String>) {
    if let (Some(_), None) = (before, after) {
        return describe_deleted_file(w, rel);
    }
    if let Some(item) = rel.strip_suffix(REQUEST_SUFFIX) {
        if let (Ok(path), Some(new)) = (ItemPath::parse(item), parsed::<RequestDoc>(after)) {
            return describe_request(w, place, &path, parsed(before).as_ref(), &new);
        }
    } else if let (Some((request, _)), Some(new)) = (example_of_rel(rel), parsed::<ResponseExample>(after)) {
        return describe_example(w, request, parsed(before).as_ref(), &new);
    } else if rel.ends_with(&format!("/{DASHBOARDS_DIR}/{CHECKS_FILE}")) {
        return describe_checks(w, place, before.map_or("", String::as_str), after.map_or("", String::as_str));
    } else if rel.ends_with(&format!("/{STATE_FILE}")) {
        return w.say("Remembers", "what the API file said, to compare the next one with");
    } else if rel.ends_with(PANEL_SUFFIX) {
        if let Some(panel) = parsed::<Panel>(after) {
            let id = rel.split_once(&format!("/{DASHBOARDS_DIR}/")).and_then(|(collection, name)| PanelRef::new(collection, name.strip_suffix(PANEL_SUFFIX)?).ok());
            describe_panel(w, &panel, before.is_none(), id.is_some_and(|id| starts_by_setting(place, &id.collection, &ApprovalPlace::panel(&id.name))));
            return w.text_diff("Panel file", before.map_or("", String::as_str), after.map_or("", String::as_str), MAX_FILE_LINES);
        }
    } else if let (Some(new), Some(Ok(folder))) = (parsed::<FolderSettings>(after), rel.rsplit_once('/').map(|(folder, _)| ItemPath::parse(folder))) {
        return describe_folder(w, place, &folder, &parsed(before).unwrap_or_default(), &new);
    }
    w.say("File", rel);
    w.text_diff(FOLDER_FILE, before.map_or("", String::as_str), after.map_or("", String::as_str), MAX_FILE_LINES);
}

/// An example or a panel (`workspace_trash_entries`).
fn describe_deleted_file(w: &mut SummaryWriter, rel: &str) {
    let panel = rel.strip_suffix(PANEL_SUFFIX).and_then(|name| name.split_once(&format!("/{DASHBOARDS_DIR}/")));
    match (example_of_rel(rel), panel) {
        (Some((request, label)), _) => w.say("Deletes", format!("example {label} of {request}")),
        (_, Some((collection, name))) => w.say("Deletes", format!("panel {name} of {collection}")),
        _ => w.say("Deletes", rel),
    }
    w.say("Undo", IN_TRASH);
}

fn describe_example(w: &mut SummaryWriter, request: &str, before: Option<&ResponseExample>, new: &ResponseExample) {
    let text = |example: &ResponseExample| {
        let headers: String = example.response.headers.iter().map(|(name, value)| format!("{name}: {value}\n")).collect();
        let body = example.response.body.clone().unwrap_or_default();
        format!("{headers}\n{}", format_json(&body).unwrap_or(body))
    };
    let response = &new.response;
    let what = format!("{} of {request}: {} {}, {} bytes", new.label, response.status, response.status_text, response.size_bytes);
    if before.is_some() { w.warn("Replaces example", what) } else { w.say("New example", what) }
    if !new.note.is_empty() {
        w.say("Note", &new.note);
        w.detail("Note", [(DiffKind::Added, new.note.as_str())]);
    }
    w.text_diff("Response", &before.map(text).unwrap_or_default(), &text(new), MAX_EXAMPLE_LINES);
}

fn describe_folder(w: &mut SummaryWriter, place: SummaryPlace, folder: &ItemPath, old: &FolderSettings, new: &FolderSettings) {
    w.say("Applies to", format!("everything that inherits in {}", item_text(place, folder).0));
    let moved = describe_moved_requests(w, place, folder, old, new);
    if old.base_url != new.base_url {
        w.change("Base URL", &old.base_url, &new.base_url);
        if !moved && let Ok(scope) = folder.join("request").map(|path| AddressScope::of_agent(place, &path)) {
            // The variables may change with it.
            let place = |settings: &FolderSettings| {
                let own = |text: &str| settings.variables.iter().rev().filter(|v| v.enabled).fold(text.to_string(), |text, v| text.replace(&format!("{{{{{}}}}}", v.key.trim()), &v.value));
                named_origin(&scope.filled(&own(&settings.base_url)))
            };
            let (from, to) = (place(old), place(new));
            if from != to && !old.base_url.is_empty() {
                w.warn("Goes to", format!("{to} instead of {from}"));
            } else if from != to {
                w.say("Goes to", to);
            }
        }
    }
    if old.auth != new.auth {
        w.change("Auth", &auth_text(&old.auth), &auth_text(&new.auth));
    }
    rows(w, "Headers", &old.headers, &new.headers);
    rows(w, "Variables", &old.variables, &new.variables);
    hooks(w, &old.hooks, &new.hooks);
    description(w, &old.docs, &new.docs);
}

/// The setting "Agent approvals" stands in for the user's yes to a panel or check.
pub(crate) fn starts_by_setting(place: SummaryPlace, collection: &str, at: &ApprovalPlace) -> bool {
    defaults_of(place.ws, collection).is_ok_and(|defaults| defaults.let_through(at))
}

pub(crate) const STARTS_BY_SETTING: &str = "at once, by your setting \"Permissions\", if its environment lets schedules send";

fn describe_panel(w: &mut SummaryWriter, panel: &Panel, new: bool, by_setting: bool) {
    let with = panel.environment.as_ref().map_or_else(|| "without an environment".to_string(), |name| format!("with environment {name}"));
    w.say(if new { "New panel" } else { "Panel" }, &panel.title);
    if let Some(rule) = &panel.response_value {
        let of = panel.environment.as_ref().map_or_else(|| "in any environment".to_string(), |name| format!("sent with environment {name}"));
        let what = if rule.source == ValueSource::Header { format!("header {}", rule.path) } else { rule.path.clone() };
        w.say("Collects", format!("{what} of every response of {} {of}, yours included. Sends nothing", panel.request));
        return w.say("Starts", if by_setting { "at once, by your setting \"Permissions\"" } else { "after you confirm the panel" });
    }
    match panel.refresh_minutes {
        Some(minutes) => {
            w.warn("Schedule", format!("sends {} every {minutes} min {with}", panel.request));
            w.say("Starts", if by_setting { STARTS_BY_SETTING } else { "after you approve it in the Monitor" });
        }
        None => w.say("Sends", format!("{} {with}, only on \"Refresh now\"", panel.request)),
    }
    let reads = [&panel.rule.value, &panel.rule.items, &panel.rule.x, &panel.rule.y];
    w.say("Draws", name_list(reads.into_iter().flatten().map(String::as_str)));
}

fn describe_delete(w: &mut SummaryWriter, place: SummaryPlace, path: &ItemPath) {
    let (what, inside) = item_text(place, path);
    if inside.len() > MANY_ITEMS { w.warn("Deletes", what) } else { w.say("Deletes", what) }
    w.say("Undo", IN_TRASH);
    w.detail("Deleted", inside.iter().take(MAX_LISTED).map(|path| (DiffKind::Removed, path.as_str())));
    if inside.len() > MAX_LISTED {
        w.detail(&format!("… {} more", inside.len() - MAX_LISTED), []);
    }
}

pub(crate) fn describe_change(w: &mut SummaryWriter, place: SummaryPlace, change: &Change) {
    match change {
        Change::File { rel, before, after } => file(w, place, rel, before.as_ref(), after.as_ref()),
        Change::Folder { implicit: true, .. } => {}
        Change::Folder { rel, .. } => w.say(if rel.contains('/') { "New folder" } else { "New collection" }, rel),
        Change::Move { from, to, .. } if from == to => w.say("Moves", format!("{from} to another position among its neighbours")),
        Change::Move { from, to, .. } => {
            // Afterwards it is at the new place.
            let (what, _) = item_text(place, if place.ws.exists(from) { from } else { to });
            let inside = what.split_once(" with ").map_or_else(String::new, |(_, count)| format!(", with {count}"));
            let renamed = from.parent() == to.parent();
            w.change(if renamed { "Renames" } else { "Moves" }, from.as_str(), &format!("{to}{inside}"));
            if !renamed {
                w.say("Inherits", "auth, base URL and headers of the new place");
                describe_moved_item(w, place, from, to);
            }
            if from.parent().is_some() && from.collection() != to.collection() {
                w.say("Collection", format!("{} instead of {}: other environments and allowed hosts", to.collection(), from.collection()));
            }
        }
        Change::Delete { path, .. } => describe_delete(w, place, path),
        Change::Restore { path, .. } => w.say("Restores", format!("{path} from the trash")),
        Change::NewEnvironment { collection, environment } => describe_new_environment(w, collection, environment),
        Change::Environment(change) => describe_environment_change(w, place, change),
        Change::Variables { collection, environment, edits, before, .. } => describe_variables(w, place, (collection, environment), edits, before.as_ref()),
        Change::Color { folder, before, after } => w.say("Color", color_text(folder, before.as_deref(), after.as_deref())),
        Change::RenamePanel(rename) => {
            w.say("Renames panel", format!("{} of {} → {}", rename.from.name, rename.from.collection, rename.to.name));
            if let Some(panel) = &rename.after {
                let by_setting = [&rename.from, &rename.to].iter().all(|id| starts_by_setting(place, &id.collection, &ApprovalPlace::panel(&id.name)));
                describe_panel(w, panel, false, by_setting);
                w.text_diff("Panel file", &rename.before, &serde_json::to_string_pretty(panel).unwrap_or_default(), MAX_FILE_LINES);
            }
        }
        Change::Order { parent, after, .. } => describe_order(w, parent.as_ref(), after),
    }
}

fn describe_order(w: &mut SummaryWriter, parent: Option<&ItemPath>, after: &[String]) {
    let place = parent.map_or("the collections", ItemPath::as_str);
    w.say("Orders", format!("{place}: {}", name_list(after.iter().map(String::as_str))));
    w.detail("New order", after.iter().map(|name| (DiffKind::Same, name.as_str())));
}

/// "shop/users: default → Red"
pub(crate) fn color_text(folder: &ItemPath, before: Option<&str>, after: Option<&str>) -> String {
    format!("{folder}: {} → {}", before.unwrap_or("default"), after.unwrap_or("default"))
}

/// The change of one example into another name: the new file, and the old one gone.
fn describe_renamed_example(w: &mut SummaryWriter, changes: &[Change]) -> bool {
    let [Change::File { rel: to, before: None, after: Some(new) }, Change::File { rel: from, before: Some(old), after: None }] = changes else { return false };
    let (Some((request, old_label)), Some((_, new_label))) = (example_of_rel(from), example_of_rel(to)) else { return false };
    w.say("Renames example", format!("{old_label} of {request} → {new_label}"));
    let note = |text: &String| parsed::<ResponseExample>(Some(text)).map(|example| example.note).unwrap_or_default();
    let (old, new) = (note(old), note(new));
    if old != new {
        w.change("Note", &old, &new);
    }
    true
}

/// The changes of one call.
pub(crate) fn describe_changes(w: &mut SummaryWriter, place: SummaryPlace, changes: &[Change]) {
    if describe_renamed_example(w, changes) {
        return;
    }
    // The settings of a folder and its colour are one thing to the user.
    let own = changes.iter().filter(|change| !matches!(change, Change::Folder { implicit: true, .. } | Change::Color { .. })).count();
    let colors = changes.iter().filter(|change| matches!(change, Change::Color { .. })).count();
    let own = own.max(colors);
    let whole_environments = changes.iter().all(|change| matches!(change, Change::NewEnvironment { .. } | Change::Environment(_)));
    if own > 1 && !whole_environments { describe_batch(w, place, changes) } else { changes.iter().for_each(|change| describe_change(w, place, change)) }
}

/// For changes that were made or staged already.
pub(crate) fn summary_of_changes(place: SummaryPlace, changes: &[Change]) -> crate::action_summary::ActionSummary {
    let mut w = SummaryWriter::new(place.mask);
    describe_changes(&mut w, place, changes);
    w.finish(&[])
}
