//! The hooks of one send: whether it may start, what a script gets, and the checks on what it made of the request.
//! A script the user approved may still go wrong, or be fooled by an answer, so every rule about where secrets go is
//! applied again to the request it leaves behind.

use crate::caller_policy::Caller;
use crate::captured_values::{Keeper, Place};
use crate::cookie_session::header_with_names;
use crate::environment_store::Environment;
use crate::git_repository_trust::{RepositoryAccess, repository_access};
use crate::hook_chain::{ChainOf, HookChain, PlannedHook};
use crate::hook_engine::run_hook;
use crate::hook_engine_report::DERIVED;
use crate::hook_engine_types::*;
use crate::hook_gateway_host::GatewayHost;
use crate::hook_output_for_agents::got_at_a_secret;
use crate::hook_review::HOOK_WAITS;
use crate::hook_run_note::HookTrail;
use crate::http_request_sender::{ResolvedRequest, ResponseData};
use crate::http_transfer::CANCELLED;
use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::request_payload::RequestPayload;
use crate::secret_mask::SecretSet;
use crate::send_gateway::Job;
use crate::send_gateway_attempt::Ready;
use crate::send_gateway_guard::{Filled, guard, load_of};
use crate::send_gateway_parts::{Stop, own_cookie, set_cookie_row};
use crate::send_gateway_policy::{refuse_guess_in_output, refuse_guess_of_hooks, refuse_late_guess};
use crate::send_gateway_transfer::Exchanged;
use crate::send_gateway_types::SendContext;
use crate::send_record::MaskedSendRecord;
use crate::send_target::Target;
use reqwest::Url;
use std::collections::BTreeSet;

const UNTRUSTED: &str = "Hooks do not run until you trust this repository";
const NOT_SAVED: &str = "The hooks of a request run only when it is saved in a collection";
pub(crate) const MOVED: &str = "A hook changed where this request goes";

/// Reads the hooks around `doc` into `target`, once for the whole send. An error when one of them must not run: then
/// nothing is asked, run or sent.
pub(crate) fn plan_hooks(ctx: &SendContext, target: &mut Target, collection: Option<&str>, path: Option<&ItemPath>, doc: &RequestDoc, caller: Caller) -> Result<(), Stop> {
    // A handshake is no request of its own; `websocket_session` says that no hook runs.
    if ctx.upgrade.is_some() {
        return Ok(());
    }
    if let (Some(from), Some(collection)) = (&ctx.from_hook, collection) {
        if let Some(why) = from.refusal {
            return Err(Stop::Denied(why.into()));
        }
        let chain = chain_of(ctx, target, collection, path, doc, caller).map_err(|error| Stop::Failed(format!("{error:#}")))?;
        // Nobody watches a run, so nobody would see that a signature is missing, say.
        if ctx.run.is_some() {
            refuse_waiting(&chain)?;
        }
        if !chain.is_empty() {
            from.note_without_hooks();
        }
        return Ok(());
    }
    let saved_in = collection.filter(|_| path.is_some());
    if saved_in.is_none() && !doc.hooks.is_empty() {
        return Err(Stop::HookRefused(NOT_SAVED.into()));
    }
    let Some(collection) = collection else { return Ok(()) };
    target.hooks = chain_of(ctx, target, collection, path, doc, caller).map_err(|error| Stop::Failed(format!("{error:#}")))?;
    if target.hooks.is_empty() {
        return Ok(());
    }
    if matches!(repository_access(&ctx.workspace), RepositoryAccess::Untrusted { .. } | RepositoryAccess::Refused { .. }) {
        return Err(Stop::HookRefused(UNTRUSTED.into()));
    }
    refuse_waiting(&target.hooks)
}

fn refuse_waiting(chain: &HookChain) -> Result<(), Stop> {
    if chain.waiting.is_empty() {
        return Ok(());
    }
    let places: Vec<String> = chain.waiting.iter().map(|hook| hook.place.to_string()).collect();
    Err(Stop::HookRefused(format!("{HOOK_WAITS}: {}", places.join(", "))))
}

pub(crate) fn chain_of(ctx: &SendContext, target: &Target, collection: &str, path: Option<&ItemPath>, doc: &RequestDoc, caller: Caller) -> anyhow::Result<HookChain> {
    ChainOf { path, collection, doc, inherited: &target.inherited, caller, unconfirmed: ctx.unconfirmed_hooks.as_deref() }.build(&target.hook_approvals)
}

pub(crate) fn given(real: &ResolvedRequest) -> HookRequest {
    let body = match &real.body {
        None => HookBody::None,
        Some(RequestPayload::Bytes(bytes)) => std::str::from_utf8(bytes).map_or(HookBody::NotText, |text| HookBody::Text(text.into())),
        Some(_) => HookBody::NotText,
    };
    HookRequest { method: real.method.clone(), url: real.url.clone(), headers: real.headers.clone(), body }
}

/// Where a request goes, as far as a hook can change it. A shared front server routes by `Host`.
pub(crate) fn destination(request: &HookRequest) -> (String, Option<String>, Vec<String>) {
    let origin = Url::parse(&request.url).ok().map(|url| url.origin().ascii_serialization());
    let hosts = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("host")).map(|(_, value)| value.trim().to_ascii_lowercase());
    (request.method.clone(), origin, hosts.collect())
}

/// The secrets the hooks of this send got at: what they found by value, and every name they asked for that is not
/// certainly a visible variable. What a hook made does not count: the secrets it made it from are there themselves.
/// `answers`: see `HookTrail`.
pub(crate) fn secrets_read(reads: &HookReads, answers: &BTreeSet<String>, scope: &Environment) -> Vec<String> {
    let is_visible = |name: &str| {
        let mut same = scope.variables.iter().filter(|var| var.enabled && var.key.trim() == name).peekable();
        same.peek().is_some() && same.all(|var| !var.secret)
    };
    let asked = reads.read.iter().map(|name| name.trim()).filter(|name| !is_visible(name));
    let found = reads.secrets.iter().chain(answers).map(String::as_str);
    let names: BTreeSet<&str> = asked.chain(found).filter(|name| *name != DERIVED).collect();
    names.into_iter().map(String::from).collect()
}

/// What `hooks` left behind.
struct Ran {
    request: HookRequest,
    failed: Option<(String, HookError)>,
    /// Values of commands that ran for them.
    new: Vec<(String, String)>,
    /// The hook that wants the request sent once more, which it may.
    retry: Option<String>,
}

/// Runs `hooks` until one fails or makes the request go out again. `secrets` = what is known before the first one.
/// `no_retry` = why the request may not be sent once more.
fn run_all(hooks: Vec<PlannedHook>, stage: HookStage, mut request: HookRequest, response: Option<&HookResponse>, mut secrets: HookSecrets, mut host: GatewayHost, no_retry: Option<String>) -> Ran {
    let (mut failed, mut retry) = (None, None);
    let cancel = host.ctx.cancel.clone();
    for hook in hooks {
        host.hook = hook.clone();
        // The hook before this one may have fetched a value.
        secrets.known.merge(host.target.mask.clone());
        let input = HookInput { stage, script: hook.script.clone(), request: request.clone(), response: response.cloned(), secrets: secrets.clone() };
        let outcome = run_hook(input, &mut host, cancel.clone());
        let name = hook.place.to_string();
        failed = outcome.error.clone().map(|error| (name.clone(), error));
        if outcome.retry && failed.is_none() {
            match &no_retry {
                Some(why) => host.trail.now.remarks.push(why.clone()),
                None => retry = Some(name.clone()),
            }
        }
        if host.caller.is_agent() {
            let mut known = secrets.known.clone();
            known.merge(host.target.mask.clone());
            let reads = host.trail.reads_with(&HookReads { read: outcome.read.clone(), secrets: outcome.secrets.clone(), derived: Vec::new() });
            let found = secrets_read(&reads, &host.trail.answers, host.scope);
            let got_at_one = got_at_a_secret(&host.hook.script, &outcome, &host.trail.now, &reads, &found, &host.scope.vars(), &known);
            host.trail.note_for_agents(&hook, stage == HookStage::After, &request, &outcome, got_at_one);
        }
        let left = outcome.request.clone();
        host.trail.add(name, &request, outcome);
        request = left;
        if failed.is_some() || retry.is_some() {
            break;
        }
    }
    Ran { request, failed, new: host.new, retry }
}

/// The answer as a script reads it. A disguised secret would leave the script in a form no mask finds.
pub(crate) fn answer_for_script<'a>(response: &mut ResponseData, secrets: impl IntoIterator<Item = &'a SecretSet>) -> HookResponse {
    secrets.into_iter().for_each(|secrets| response.check_charset(secrets));
    let body = response.full_body().ok().and_then(|bytes| response.text_of(&bytes, true).map(|body| body.text.into_owned()));
    HookResponse { status: response.status, headers: response.headers.clone(), body: body.unwrap_or_default().into(), time_ms: response.elapsed_ms }
}

/// What the hooks around a request with the secrets `carried` may come across. `known`: for agents, those of the workspace.
fn hook_secrets(mask: &SecretSet, known: &Option<SecretSet>, carried: &[String]) -> HookSecrets {
    let mut all = mask.clone();
    known.iter().for_each(|known| all.merge(known.clone()));
    HookSecrets { known: all, carried: carried.to_vec() }
}

fn place<'a>(ctx: &'a SendContext, record: &'a MaskedSendRecord) -> Place<'a> {
    Place { ws: &ctx.workspace, collection: record.collection.as_deref(), keeper: Keeper::Hook }
}

/// The hooks before the request. `None` when there are none; else what goes on the wire instead of `ready`, after every
/// check. `again`: this is the second request of the send. What a hook wrote since `ready` was made is not in it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_before(ctx: &SendContext, doc: &RequestDoc, scope: &mut Environment, target: &mut Target, caller: Caller, record: &mut MaskedSendRecord, ready: &Ready, known: &mut Option<SecretSet>, trail: &mut HookTrail, again: bool) -> Result<Option<Ready>, Stop> {
    let Some(first) = target.hooks.before.first().cloned() else { return Ok(None) };
    let (hooks, before) = (target.hooks.before.clone(), given(&ready.filled.real));
    let secrets = hook_secrets(&ready.filled.mask, known, &ready.load.secrets);
    let host = GatewayHost { ctx, doc, target: &mut *target, scope: &mut *scope, caller, record: &*record, known: known.as_ref(), trail: &mut *trail, hook: first, new: Vec::new() };
    let Ran { request: after, failed, new, .. } = run_all(hooks, HookStage::Before, before.clone(), None, secrets, host, None);

    let mut mask = ready.filled.mask.clone();
    mask.merge(target.mask.clone());
    trail.hide_derived(&mut mask, place(ctx, record)).map_err(|error| Stop::Failed(format!("{error:#}, so nothing was sent")))?;
    if let Some(known) = known {
        let job = Job { ctx, doc, scope, target, caller };
        refuse_late_guess(&job, known, &new, record)?;
        let named = || {
            let mut all = ready.filled.mask.clone();
            all.merge(known.clone());
            all.merge(target.mask.clone());
            all
        };
        // Before the notes: what a script printed is masked in them.
        refuse_guess_of_hooks(&job, trail, &before, &after, known, named, record)?;
        refuse_guess_in_output(&job, trail, known, named, record)?;
    }
    record.hooks = trail.notes(&mask, false);
    if let Some((name, error)) = failed {
        if error == HookError::Cancelled {
            return Err(Stop::Cancelled(CANCELLED.into()));
        }
        let so = if again { "the request was not sent again" } else { "nothing was sent" };
        let public = mask.mask(&format!("The hook \"{name}\" failed, so {so}"));
        let text = record.hooks.last().and_then(|note| note.error.clone()).unwrap_or_default();
        let mut hidden = mask.clone();
        known.iter().for_each(|known| hidden.merge(known.clone()));
        return Err(Stop::NoValue { for_user: format!("{public}. {text}"), public, for_agent: Some(trail.failure_for_agents(so, hidden)) });
    }

    let masked_body = record.describe_shown(doc, scope, ready.filled.shown.as_ref(), &mask);
    let masked_body = record.describe_hooked(&before, &after, masked_body, &mask);
    if caller != Caller::User && destination(&before) != destination(&after) {
        return Err(Stop::HookRefused(MOVED.into()));
    }
    let mut real = ready.filled.real.clone();
    if before.body != after.body {
        real.body = match &after.body {
            HookBody::Text(text) if !text.is_empty() => Some(text.clone().into_bytes().into()),
            _ => None,
        };
    }
    (real.method, real.url, real.headers) = (after.method, after.url, after.headers);
    if let Some(name) = target.commands.stand_in_of(&real) {
        return Err(Stop::Failed(format!("the value of \"{name}\" is not known, so nothing was sent")));
    }
    let job = Job { ctx, doc, scope, target, caller };
    let mut secrets = ready.filled.secrets.clone();
    // Also what a command gave since.
    job.target.environment.iter().for_each(|environment| secrets.merge(SecretSet::of(environment)));
    let filled = Filled { real, shown: ready.filled.shown.clone(), mask, secrets, files: Ok(None), hidden_files: ready.filled.hidden_files.clone() };
    let mut load = load_of(&job, &filled, record.environment.as_deref())?;
    // A script can reverse, cut or encode what it reads, so reading counts as carrying.
    for name in secrets_read(&trail.reads(), &trail.answers, job.scope) {
        if !load.secrets.contains(&name) {
            load.secrets.push(name);
        }
    }
    if !load.cookies.is_empty() {
        let header = header_with_names(own_cookie(&record.request_headers), &load.cookies);
        set_cookie_row(&mut record.request_headers, header);
    }
    let guarded = guard(&job, &filled, &load, ready.outside_file.clone())?;
    Ok(Some(Ready { filled, load, guarded, masked_body, outside_file: ready.outside_file.clone() }))
}

/// The hooks after the answer. It stays whatever they do, unless one of them wants the request sent once more: then its
/// name is returned, and the others wait for the next answer. `filled` is what was sent, with the secrets `carried`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_after(ctx: &SendContext, doc: &RequestDoc, scope: &mut Environment, target: &mut Target, caller: Caller, record: &MaskedSendRecord, filled: &mut Filled, carried: &[String], exchanged: &mut Exchanged, known: &mut Option<SecretSet>, trail: &mut HookTrail, no_retry: Option<String>) -> Option<String> {
    let first = target.hooks.after.first().cloned()?;
    let response = exchanged.response_mut()?;
    trail.note_answer(response);
    let answer = answer_for_script(response, known.iter().chain([&filled.mask]));
    let hooks = target.hooks.after.clone();
    let secrets = hook_secrets(&filled.mask, known, carried);
    let host = GatewayHost { ctx, doc, target: &mut *target, scope, caller, record, known: known.as_ref(), trail: &mut *trail, hook: first, new: Vec::new() };
    let Ran { new, retry, .. } = run_all(hooks, HookStage::After, given(&filled.real), Some(&answer), secrets, host, no_retry);
    known.iter_mut().for_each(|known| new.iter().for_each(|(name, value)| known.add(name, value)));
    filled.mask.merge(target.mask.clone());
    // What was made after the answer has not left the app, and until it ends this start hides it.
    let _ = trail.hide_derived(&mut filled.mask, place(ctx, record));
    retry
}
