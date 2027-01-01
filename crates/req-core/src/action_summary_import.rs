//! An import by an agent in the words of its question: the new collection, every request of it, what its folders hand
//! down, which values go to the vault (by name) and what was left out.

use crate::action_summary::{SummaryPlace, SummaryWriter, counted, name_list};
use crate::action_summary_batch::{BatchRow, describe_rows};
use crate::action_summary_changes::parsed;
use crate::action_summary_hooks::hooks;
use crate::action_summary_rows::{auth_text, rows};
use crate::chat_change::Change;
use crate::collection_settings::SETTINGS_FILE;
use crate::folder_settings::{FOLDER_FILE, FolderSettings};
use crate::import_text_plan::PlannedImport;
use crate::item_path::ItemPath;
use crate::postman_environment_plan::environment_text;
use crate::request_hooks::Hooks;
use crate::response_examples_store::{ResponseExample, example_of_rel};
use crate::text_diff::DiffKind;

/// Folder and what it hands down.
fn shared(change: &Change) -> Option<(&str, FolderSettings)> {
    let Change::File { rel, after, .. } = change else { return None };
    let (folder, name) = rel.rsplit_once('/')?;
    let settings: FolderSettings = parsed(after.as_ref()).filter(|_| name == SETTINGS_FILE || name == FOLDER_FILE)?;
    (settings != FolderSettings::default()).then_some((folder, settings))
}

fn example_text(change: &Change) -> Option<String> {
    let Change::File { rel, after, .. } = change else { return None };
    let (request, label) = example_of_rel(rel)?;
    Some(format!("{request}: {label}, {}", parsed::<ResponseExample>(after.as_ref())?.response.status))
}

fn describe_shared(w: &mut SummaryWriter, settings: &FolderSettings) {
    let old = FolderSettings::default();
    if settings.base_url != old.base_url {
        w.say("Base URL", &settings.base_url);
    }
    if settings.auth != old.auth {
        w.say("Auth", auth_text(&settings.auth));
    }
    rows(w, "Headers", &old.headers, &settings.headers);
    rows(w, "Variables", &old.variables, &settings.variables);
    hooks(w, &old.hooks, &settings.hooks);
}

/// A Postman environment: names, and what was left out in full.
fn describe_environment(w: &mut SummaryWriter, import: &PlannedImport) {
    let secrets = import.secret_names();
    w.say("New environment", environment_text(import));
    w.say("Overwrites", "nothing that exists");
    w.say("New secrets", if secrets.is_empty() { "none".to_string() } else { format!("{}: {}", secrets.len(), name_list(secrets.iter().copied())) });
    for note in &import.notes {
        w.say("Note", note);
    }
    w.detail("New secrets", secrets.iter().map(|name| (DiffKind::Added, *name)));
}

/// `place`: with the workspace the import was tried in, where the new requests are.
pub(crate) fn describe_import(w: &mut SummaryWriter, place: SummaryPlace, import: &PlannedImport) {
    if import.is_environment() {
        return describe_environment(w, import);
    }
    let requests = import.requests();
    w.say("New collection", format!("{}, from {}: {}", import.collection, import.format, counted(requests.len(), "request")));
    w.say("Overwrites", "nothing that exists");
    let environments: Vec<&str> = import.environments().map(|environment| environment.name.as_str()).collect();
    if !environments.is_empty() {
        w.say("Environments", name_list(environments));
    }
    let secrets = import.secret_names();
    if !secrets.is_empty() {
        w.say("New secrets", name_list(secrets));
    }
    let folders: Vec<(&str, FolderSettings)> = import.changes.iter().filter_map(shared).collect();
    let notes = |hooks: &Hooks| [&hooks.imported.before, &hooks.imported.after].into_iter().filter(|text| !text.is_empty()).count();
    let scripts: usize = folders.iter().map(|(_, settings)| &settings.hooks).chain(requests.iter().map(|(_, doc)| &doc.hooks)).map(notes).sum();
    if scripts > 0 {
        w.say("Scripts", format!("{scripts}, kept as notes for you to read. They never run"));
    }
    if !import.notes.is_empty() {
        w.say("Notes", format!("{}, see the details", counted(import.notes.len(), "remark")));
    }
    let examples: Vec<String> = import.changes.iter().filter_map(example_text).collect();
    if !examples.is_empty() {
        w.say("Examples", format!("{}, credentials in them hidden", examples.len()));
    }
    let new = requests.into_iter().filter_map(|(path, after)| Some(BatchRow { path: ItemPath::parse(path).ok()?, before: None, after }));
    describe_rows(w, place, &new.collect::<Vec<_>>());
    for (folder, settings) in &folders {
        let mut one = w.another();
        describe_shared(&mut one, settings);
        w.take_in(folder, one);
    }
    if !examples.is_empty() {
        w.detail("Response examples", examples.iter().map(|text| (DiffKind::Added, text.as_str())));
    }
    if !import.notes.is_empty() {
        w.detail("Notes", import.notes.iter().map(|note| (DiffKind::Same, note.as_str())));
    }
}
