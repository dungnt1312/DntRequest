//! Keeps a value that a send made as a secret variable of its environment: one a capture took from the answer, or one a
//! hook wrote with `vars.set`. Whether the user has confirmed that is for the caller to know.

use crate::agent_approval_defaults::{ApprovalPlace, defaults_of};
use crate::agent_call_trail::{not_allowed, refusal_text};
use crate::api_tool_environments::replaced_by_setting;
use crate::approvals_let_through::note_allowed_action;
use crate::caller_policy::Caller;
use crate::captured_values::{Keeper, Place};
use crate::collection_environment_store::CollectionEnvironments;
use crate::project_ref::ProjectRef;
use crate::question_fingerprint::fingerprint;
use crate::send_gateway_types::{QuestionPurpose, SendContext, SendQuestion};
use crate::send_record::MaskedSendRecord;
use anyhow::{Context, Result, bail};

/// `known`: the value it has now. `true` = nobody was asked, by the setting "Agent approvals". Another value for a secret would send the user's next requests to somebody else's account.
fn may_replace(ctx: &SendContext, caller: Caller, record: &MaskedSendRecord, name: &str, known: &str) -> Result<bool> {
    if !caller.is_agent() || ctx.run.as_ref().is_some_and(|run| run.may_replace(name)) {
        return Ok(false);
    }
    if let (Some(collection), Some(environment)) = (&record.collection, &record.environment)
        && defaults_of(&ctx.workspace, collection)?.let_through(&ApprovalPlace::secret(environment, name))
    {
        return Ok(true);
    }
    let question = SendQuestion {
        caller,
        client: ctx.client(caller),
        project: ProjectRef::of(&ctx.workspace),
        method: String::new(),
        url: String::new(),
        collection: record.collection.clone(),
        environment: record.environment.clone(),
        environment_remark: ctx.environments.remark(record.collection.as_deref(), record.environment.as_deref()),
        item_path: record.item_path.clone(),
        details: Default::default(),
        purpose: QuestionPurpose::ReplaceSecret { name: name.to_string() },
        fingerprint: fingerprint(&[known.as_bytes()]),
    };
    match not_allowed(|| (ctx.confirm_send)(&question)) {
        None => Ok(false),
        Some(why) => bail!(refusal_text(&format!("the user did not confirm that the secret variable \"{name}\" gets another value"), why, caller)),
    }
}

/// Writes `value` into the secret variable `name` of the environment of `record`. `Some` = why it was left out on purpose.
pub(crate) fn store_secret(ctx: &SendContext, caller: Caller, record: &MaskedSendRecord, name: &str, value: &str) -> Result<Option<String>> {
    let collection = record.collection.as_deref().context("the request belongs to no collection")?;
    let environment = record.environment.as_deref().context("no environment is selected")?;
    let run = ctx.run.as_deref();
    let environments = CollectionEnvironments::open(&ctx.workspace, collection)?;
    // As stored, not as this send sees it: a variable of the run may have the same name.
    let known = environments.load(environment)?.variables.into_iter().find(|v| v.secret && v.key.trim() == name);
    let mut by_setting = false;
    if let Some(known) = &known {
        if known.value == value {
            run.inspect(|run| run.note_captured(name));
            return Ok(None);
        }
        // One that was never filled in has nothing to lose.
        if !known.value.is_empty() && run.is_some_and(|run| run.protects(name)) {
            return Ok(Some(format!("the secret variable \"{name}\" already has a value and was not overwritten; later requests use the old one (--allow-overwrite-secrets permits it)")));
        }
        by_setting = may_replace(ctx, caller, record, name, &known.value)?;
        // It may still stand in an answer that comes later.
        Place { ws: &ctx.workspace, collection: Some(collection), keeper: Keeper::of(caller) }.keep_value(name, &known.value);
    }
    environments.set_variable(environment, name, value, Some(true)).with_context(|| format!("\"{name}\" was not kept"))?;
    if by_setting {
        note_allowed_action(&ctx.workspace, replaced_by_setting(collection, environment, name, (caller, ctx.client(caller)), false));
    }
    if let Some(run) = run {
        run.drop_visible(name);
        run.note_stored(name);
        run.note_captured(name);
    }
    Ok(None)
}

/// Keeps `value`, which is no secret, as the visible variable `name` of the environment of `record`, and for the later requests of a
/// run. A schedule keeps it for its run alone: a changed visible variable would make the user approve it again.
pub(crate) fn store_visible(ctx: &SendContext, caller: Caller, record: &MaskedSendRecord, name: &str, value: &str) -> Result<()> {
    let collection = record.collection.as_deref().context("the request belongs to no collection")?;
    let environment = record.environment.as_deref().context("no environment is selected")?;
    if caller != Caller::Schedule {
        let environments = CollectionEnvironments::open(&ctx.workspace, collection)?;
        if !environments.load(environment)?.variables.iter().any(|var| var.key.trim() == name && var.value == value) {
            environments.set_variable(environment, name, value, Some(false)).with_context(|| format!("\"{name}\" was not kept"))?;
        }
    }
    ctx.run.iter().for_each(|run| run.set_visible(name, value));
    Ok(())
}
