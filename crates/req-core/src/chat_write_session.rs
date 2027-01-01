//! The tools of one chat turn: journals every write and, in review mode, stages it instead of
//! writing it. The model is told "staged for review"; `mark_tool_result` later rewrites that with
//! what the user decided. Deleting and restoring are never staged: a delete asks the user itself.

use crate::action_summary::SummaryPlace;
use crate::action_summary_changes::summary_of_changes;
use crate::agent_call_recorder::{UndoPlace, recorded};
use crate::agent_call_trail::not_allowed;
use crate::agent_call_trail::AgentCall;
use crate::agent_tool_gate::{check_arguments, run_gated};
use crate::api_tool_dashboard::ensure_may_schedule;
use crate::api_tool_delete_entry::{DELETE_ENTRY, planned_deletion};
use crate::api_tool_environments::{known_environment, with_confirmed_replacement};
use crate::api_tool_hooks::add_hooks_of_folder;
use crate::api_tool_items::read_from;
use crate::api_tool_folder_settings::{ensure_hides_no_secret, mask_texts};
use crate::api_tool_registry::{ToolContext, default_registry, path_arg, required_str};
use crate::api_tool_import_collection::{IMPORT_COLLECTION, stage_update};
use crate::api_tool_save_environment::{SAVE_ENVIRONMENT, planned_environment};
use crate::api_tool_scheduled_checks::{LIST_CHECKS, SAVE_CHECK, check_saved, list_with_definitions, planned_check};
use crate::api_tool_save_example::{SAVE_EXAMPLE, example_saved, planned_example_changes};
use crate::api_tool_run::run_with_definitions as run_folder_with_definitions;
use crate::api_tool_send::run_with_definitions;
use crate::api_tool_trash_and_move::planned_entry_restore;
use crate::chat_change::{Change, apply_together};
use crate::chat_change_capture::{folder_settings_rel, is_write_tool, run_captured};
use crate::chat_change_journal::{ChangeJournal, ChangeState, JournalEntry, keys_of, overlaps};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::chat_staging_workspace::StagingWorkspace;
use crate::collection_settings::CollectionSettings;
use crate::dashboard_panel_rename::renames_without_environment;
use crate::item_path::ItemPath;
use crate::llm_chat_agent_loop::mark_tool_result;
use crate::response_examples_store::EXAMPLES_SUFFIX;
use crate::staged_environments::StagedEnvironments;
use crate::variable_edit::{SET_VARIABLE, SET_VARIABLES, SetCall};
use crate::workspace_store::Workspace;
use crate::mcp_action_question::{ActionQuestion, ConfirmAction};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, PoisonError};

pub const STAGED_NOTE: &str = "staged for review: not written yet. The user applies or discards it; carry on as if it will be applied.";

/// Behind the names of the secrets.
const OLD_VALUE_NOTE: &str = "(secret) exists already: requests go on with what is stored for it, also when that is empty, until the user applies the change";

pub type SharedJournal = Arc<Mutex<ChangeJournal>>;

pub struct ChatWriteSession {
    ctx: ToolContext,
    review: bool,
    journal: SharedJournal,
    turn: u64,
    /// Made on first need: a turn that only reads never copies the workspace.
    staging: Mutex<Option<StagingWorkspace>>,
}

impl ChatWriteSession {
    pub fn new(ctx: ToolContext, review: bool, journal: SharedJournal, turn: u64) -> Self {
        Self { ctx, review, journal, turn, staging: Mutex::new(None) }
    }

    /// `ctx` of the call, for the words of the change; they are masked with the secrets of the real workspace.
    fn record(&self, ctx: &ToolContext, call_id: &str, state: ChangeState, changes: Vec<Change>) {
        if !changes.is_empty() {
            // `run_gated` has read them a moment ago; without them there are no words.
            let summary = workspace_secrets(&ctx.workspace).map_or_else(|_| Default::default(), |mask| {
                let made = || summary_of_changes(SummaryPlace { ws: &ctx.workspace, mask: &mask, environments: &ctx.environments }, &changes);
                ctx.agent.summary().map_or_else(made, |shown| shown.masked(&mask))
            });
            ctx.agent.note_summary(&summary);
            self.journal.lock().unwrap_or_else(PoisonError::into_inner).record(self.turn, call_id, ctx.workspace.root(), state, changes, summary);
        }
    }

    /// The context of the review copy, with the changes still waiting replayed onto it.
    fn staged_context(&self, ctx: &ToolContext, staging: &mut Option<StagingWorkspace>, needed: bool) -> Result<Option<ToolContext>> {
        if staging.is_none() {
            let journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
            if !needed && journal.pending().next().is_none() {
                return Ok(None);
            }
            let copy = StagingWorkspace::copy_of(&ctx.workspace)?;
            for change in journal.pending().flat_map(|e| &e.changes) {
                // Environment changes need the vault, which the copy has none of. A change the
                // workspace has moved away from is skipped; applying it will say so.
                if !matches!(change, Change::Variables { .. } | Change::NewEnvironment { .. } | Change::Environment(_)) {
                    let _ = change.clone().apply(&copy.workspace);
                }
            }
            *staging = Some(copy);
        }
        Ok(staging.as_ref().map(|s| ToolContext { workspace: s.workspace.clone(), agent: ctx.agent.clone().on_copy_of(&ctx.workspace), ..ctx.clone() }))
    }

    pub fn run(&self, call_id: &str, name: &str, args: &Value) -> Result<Value> {
        self.recorded(name, args, |ctx| run_gated(ctx, name, args, |args| self.run_tool(ctx, call_id, name, args)))
    }

    /// A tool of an external server: `call` runs it, asking with the function it is given. Arguments
    /// that hold a secret's value are refused.
    pub fn run_external(&self, name: &str, args: &Value, confirm: &ConfirmAction, call: impl FnOnce(&ConfirmAction) -> Result<Value>) -> Result<Value> {
        self.recorded(name, args, |ctx| {
            let secrets = check_arguments(ctx, args)?;
            let (agent, confirm) = (ctx.agent.clone(), confirm.clone());
            call(&(Arc::new(move |question: &ActionQuestion| agent.watch(|| confirm(&question.masked(&secrets)))) as ConfirmAction))
        })
    }

    /// With a row in the agent activity log. All calls of a turn name the turn: it is undone as a whole.
    fn recorded(&self, name: &str, args: &Value, run: impl FnOnce(&ToolContext) -> Result<Value>) -> Result<Value> {
        let (journal, staged) = {
            let journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
            let waiting = journal.pending().filter(|entry| self.review && entry.root == self.ctx.workspace.root());
            (journal.id().to_string(), StagedEnvironments::of(waiting.flat_map(|entry| &entry.changes)))
        };
        let agent = AgentCall::new(None, Some(journal.clone())).with_staged(staged);
        recorded(&ToolContext { agent, ..self.ctx.clone() }, name, args, |ctx| (run(ctx), Some(UndoPlace { journal, turn: self.turn })))
    }

    fn run_tool(&self, ctx: &ToolContext, call_id: &str, name: &str, args: &Value) -> Result<Value> {
        if !is_write_tool(name) {
            return self.read(ctx, name, args);
        }
        if !self.review {
            let (mut replaces, mut moved) = (None, None);
            if let Some(question) = ActionQuestion::of_moved_requests(ctx, name, args)? {
                ctx.agent.note_summary(&question.summary);
                moved = question.allowed_by_setting(ctx, name, args)?;
                if moved.is_some() {
                    // Nothing to ask.
                } else if let Some(why) = not_allowed(|| (ctx.confirm_delete)(&question)) {
                    bail!("{why}.");
                } else {
                    question.ensure_unchanged(ctx, name, args)?;
                    replaces = question.replaced_secrets(ctx, name, args)?;
                }
            }
            let (result, changes) = match replaces {
                Some(secrets) => run_captured(&with_confirmed_replacement(ctx, secrets), name, args)?,
                None => run_captured(ctx, name, args)?,
            };
            self.record(ctx, call_id, ChangeState::Applied, changes);
            if let Some(moved) = moved {
                moved.note(ctx);
            }
            return Ok(result);
        }
        if names_an_environment(ctx, name, args) && let Some(place) = args["collection"].as_str().or(args["path"].as_str()).or(args["update"].as_str()) {
            ctx.agent.staged.ensure_no_rename_waits(place.split('/').next().unwrap_or_default())?;
        }
        let mut staging = self.staging.lock().unwrap_or_else(PoisonError::into_inner);
        match name {
            SAVE_ENVIRONMENT => {
                let copy = self.staged_context(ctx, &mut staging, false)?;
                let planned = planned_environment(ctx, args, copy.as_ref().map(|copy| &copy.workspace))?;
                let result = staged_result(planned.answer());
                self.record(ctx, call_id, ChangeState::Pending, planned.changes);
                Ok(result)
            }
            DELETE_ENTRY => {
                // Asked about and done at once, like deleting an item: nothing that waits may be about the same.
                let planned = planned_deletion(ctx, args)?;
                self.ensure_nothing_waits_for(ctx, &planned.changes)?;
                let (result, changes) = run_captured(ctx, name, args)?;
                self.record(ctx, call_id, ChangeState::Applied, changes);
                // The next call makes a new copy.
                *staging = None;
                Ok(result)
            }
            IMPORT_COLLECTION if args["update"].is_string() => {
                let collection = ItemPath::parse(required_str(args, "update")?)?;
                ctx.agent.staged.ensure_none_waits(collection.as_str())?;
                ensure_collection_id(ctx, staging.as_ref(), &collection)?;
                let copy = self.staged_context(ctx, &mut staging, true)?.ok_or_else(|| anyhow::anyhow!("no review copy"))?.workspace;
                let (result, changes) = stage_update(ctx, &copy, args)?;
                self.record(ctx, call_id, ChangeState::Pending, changes);
                Ok(staged_result(result))
            }
            SAVE_CHECK => {
                let copy = self.staged_context(ctx, &mut staging, true)?.ok_or_else(|| anyhow::anyhow!("no review copy"))?.workspace;
                // The policy is checked where it is; the request may be a staged one.
                let (check, change) = planned_check(ctx, &copy, args)?;
                let changes = vec![change];
                apply_together(&mut changes.clone(), &copy)?;
                self.record(ctx, call_id, ChangeState::Pending, changes);
                Ok(staged_result(check_saved(&ctx.workspace, &check, false)))
            }
            SET_VARIABLE | SET_VARIABLES => {
                let copy = self.staged_context(ctx, &mut staging, false)?;
                self.stage_variables(ctx, copy.as_ref(), call_id, name, args)
            }
            SAVE_EXAMPLE => {
                let copy = self.staged_context(ctx, &mut staging, true)?.ok_or_else(|| anyhow::anyhow!("no review copy"))?.workspace;
                mirror_example(&ctx.workspace, &copy, args)?;
                let changes = planned_example_changes(ctx, &copy, args)?;
                // Later calls of the turn build on it.
                apply_together(&mut changes.clone(), &copy)?;
                self.record(ctx, call_id, ChangeState::Pending, changes);
                Ok(staged_result(example_saved(args)))
            }
            "delete_item" | "restore_item" => {
                if name == "restore_item" && let Some((_, change)) = planned_entry_restore(&ctx.workspace, args)? {
                    self.ensure_nothing_waits_for(ctx, &[change])?;
                    let (result, changes) = run_captured(ctx, name, args)?;
                    self.record(ctx, call_id, ChangeState::Applied, changes);
                    *staging = None;
                    return Ok(result);
                }
                let path = args["path"].as_str().and_then(|p| ItemPath::parse(p).ok());
                let only_staged = name == "delete_item" && path.is_some_and(|p| !ctx.workspace.exists(&p));
                let staged = self.staged_context(ctx, &mut staging, only_staged)?;
                match staged {
                    // Something that exists only in the review copy: dropping it there is enough.
                    Some(mut copy) if only_staged => {
                        copy.confirm_delete = Arc::new(|_| true);
                        let (result, changes) = run_captured(&copy, name, args)?;
                        self.record(ctx, call_id, ChangeState::Pending, changes);
                        Ok(staged_result(result))
                    }
                    copy => {
                        let (result, changes) = run_captured(ctx, name, args)?;
                        let happened = !changes.is_empty();
                        self.record(ctx, call_id, ChangeState::Applied, changes);
                        if let Some(mut copy) = copy.filter(|_| happened) {
                            copy.confirm_delete = Arc::new(|_| true);
                            // The copy has its own trash; a restore it cannot mirror is harmless.
                            let _ = default_registry().run(&copy, name, args);
                        }
                        Ok(result)
                    }
                }
            }
            _ => {
                if name == "save_folder_settings" {
                    ensure_hides_no_secret(ctx, args)?;
                    // A colour is in no file.
                    let only_color = args["settings"].as_object().is_some_and(|settings| settings.keys().all(|key| key == "color"));
                    if !only_color {
                        ensure_collection_id(ctx, staging.as_ref(), &path_arg(args, "path")?)?;
                    }
                }
                if name == "save_dashboard_panel" {
                    // The copy has no trusted store, so the policy is checked where it is.
                    ensure_may_schedule(ctx, args)?;
                }
                let copy = self.staged_context(ctx, &mut staging, true)?.ok_or_else(|| anyhow::anyhow!("no review copy"))?;
                let (result, changes) = run_captured(&copy, name, args)?;
                self.record(ctx, call_id, ChangeState::Pending, changes);
                Ok(staged_result(masked(ctx, name, result)?))
            }
        }
    }

    fn ensure_nothing_waits_for(&self, ctx: &ToolContext, changes: &[Change]) -> Result<()> {
        let touched = keys_of(changes);
        // A colour or an order is about the folder, not about an entry that belongs to it.
        let about_entries = |entry: &JournalEntry| entry.changes.iter().filter(|change| !matches!(change, Change::Color { .. } | Change::Order { .. })).flat_map(Change::keys).collect::<Vec<_>>();
        let journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        let waits = journal.pending().filter(|entry| entry.root == ctx.workspace.root()).any(|entry| overlaps(&about_entries(entry), &touched));
        ensure!(!waits, "a change of this waits for the user's review; it can be deleted or restored after the user applied or discarded that");
        Ok(())
    }

    /// Refused here is what could not be applied. `copy`: the review copy, which may have a collection of its own.
    fn stage_variables(&self, ctx: &ToolContext, copy: Option<&ToolContext>, call_id: &str, name: &str, args: &Value) -> Result<Value> {
        let SetCall { collection, environment, edits } = SetCall::of(ctx, name, args)?;
        ensure!(!environment.is_empty(), "the variable and environment names are required");
        let exists = [Some(ctx), copy].into_iter().flatten().any(|ctx| ctx.workspace.collection_name(&collection).is_ok());
        ensure!(exists, "collection not found: {collection}");
        let waiting = ctx.agent.staged.check(&ctx.workspace, &collection, &environment, &edits)?;
        let before = known_environment(&ctx.workspace, &collection, &environment);
        let mut result = json!({"saved": false, "collection": collection, "environment": environment, "review": STAGED_NOTE});
        match name {
            SET_VARIABLES => result["variables"] = edits.iter().map(|edit| edit.key.as_str()).collect(),
            _ => result["key"] = edits.iter().map(|edit| json!(edit.key)).next().unwrap_or_default(),
        }
        if !waiting.is_empty() {
            result["note"] = json!(format!("{} {OLD_VALUE_NOTE}", waiting.join(", ")));
        }
        self.record(ctx, call_id, ChangeState::Pending, vec![Change::Variables { collection, environment, edits, before, after: None }]);
        Ok(result)
    }

    /// Reading tools see the staged files; a send of a staged request sends the staged version.
    fn read(&self, ctx: &ToolContext, name: &str, args: &Value) -> Result<Value> {
        let registry = default_registry();
        if !self.review || !matches!(name, "list_items" | "read_request" | "read_folder_settings" | "send_request" | "run_collection" | "list_dashboard_panels" | "search_requests" | LIST_CHECKS) {
            return registry.run(ctx, name, args);
        }
        let mut staging = self.staging.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(copy) = self.staged_context(ctx, &mut staging, false)? else { return registry.run(ctx, name, args) };
        if name == "run_collection" {
            return run_folder_with_definitions(ctx, &copy.workspace, args);
        }
        if name == LIST_CHECKS {
            return list_with_definitions(ctx, &copy.workspace, args);
        }
        if name == "read_request" {
            return read_from(ctx, &copy.workspace, &path_arg(args, "path")?, args["environment"].as_str());
        }
        if name != "send_request" {
            let mut result = registry.run(&copy, name, args)?;
            if name == "read_folder_settings" {
                // The copy knows no approval.
                add_hooks_of_folder(&mut result, ctx, &copy.workspace, &path_arg(args, "path")?)?;
            }
            return masked(ctx, name, result);
        }
        // Sent from the real workspace (its secrets, policy and log), with the staged definitions.
        run_with_definitions(ctx, &copy.workspace, args)
    }
}

/// Whether the call can depend on the name of an environment. Requests, examples, colours and the order of items name none.
fn names_an_environment(ctx: &ToolContext, tool: &str, args: &Value) -> bool {
    if tool == "save_dashboard_panel" && renames_without_environment(&ctx.workspace, args) {
        return false;
    }
    matches!(tool, SET_VARIABLE | SET_VARIABLES | SAVE_ENVIRONMENT | IMPORT_COLLECTION | SAVE_CHECK | DELETE_ENTRY | "save_dashboard_panel")
}

/// The review copy has no vault, so its folder settings are masked with the real secrets.
fn masked(ctx: &ToolContext, name: &str, mut result: Value) -> Result<Value> {
    if matches!(name, "read_folder_settings" | "save_folder_settings") {
        mask_texts(&mut result, &workspace_secrets(&ctx.workspace)?);
    }
    Ok(result)
}

/// A collection gets its id in the real workspace first, so that the staged settings do not
/// bring one of their own.
fn ensure_collection_id(ctx: &ToolContext, staging: Option<&StagingWorkspace>, folder: &ItemPath) -> Result<()> {
    if folder.parent().is_some() || !ctx.workspace.root().join(folder.as_str()).is_dir() {
        return Ok(());
    }
    let rel = folder_settings_rel(folder);
    CollectionSettings::load_or_create(&ctx.workspace, folder.as_str())?;
    if let Some(copy) = staging {
        let target = copy.workspace.root().join(&rel);
        if target.parent().is_some_and(std::path::Path::is_dir) && !target.exists() {
            std::fs::copy(ctx.workspace.root().join(&rel), target)?;
        }
    }
    Ok(())
}

/// The review copy is made without examples; the one that `args` replaces or renames has to be known there.
fn mirror_example(real: &Workspace, copy: &Workspace, args: &Value) -> Result<()> {
    let path = path_arg(args, "path")?;
    mirror_file(real, copy, &path, required_str(args, "label")?)?;
    args["rename_from"].as_str().map_or(Ok(()), |from| mirror_file(real, copy, &path, from))
}

fn mirror_file(real: &Workspace, copy: &Workspace, path: &ItemPath, label: &str) -> Result<()> {
    let rel = format!("{path}{EXAMPLES_SUFFIX}/{}.json", ItemPath::parse(label)?);
    let (from, to) = (real.root().join(&rel), copy.root().join(&rel));
    if from.is_file() && !to.exists() && let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
        std::fs::copy(from, to)?;
    }
    Ok(())
}

fn staged_result(mut result: Value) -> Value {
    result["review"] = json!(STAGED_NOTE);
    result
}

/// For a reopened conversation: changes still "staged" in its history were never written.
pub fn forget_staged(history: &mut [Value]) {
    let waiting: Vec<String> = history
        .iter()
        .filter(|m| m["role"] == "tool" && m["content"].as_str().is_some_and(|c| c.contains(STAGED_NOTE)))
        .filter_map(|m| m["tool_call_id"].as_str().map(String::from))
        .collect();
    for id in waiting {
        mark_tool_result(history, &id, "never applied: this change was not written and can no longer be");
    }
}
