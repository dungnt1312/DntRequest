//! The policy step of `send_gateway`: may this caller send at all, did an agent write a secret out, and
//! what the user is asked.

use crate::caller_policy::{Access, Caller, CallerPolicy};
use crate::captured_values::has_room;
use crate::chat_outbound_redaction::{collection_of_secret, workspace_secrets};
use crate::collection_run_plan::PlannedRequest;
use crate::hook_engine_types::HookRequest;
use crate::hook_run_note::HookTrail;
use crate::http_request_sender::ResolvedRequest;
use crate::literal_request_secrets::{Supplied, guessed_secret};
use crate::project_ref::ProjectRef;
use crate::question_fingerprint::fingerprint_of_send;
use crate::request_assertions::MAX_AGENT_ASSERTIONS;
use crate::request_captures::MAX_CAPTURES;
use crate::request_model::RequestDoc;
use crate::secret_guess_guard::{HitSecret, note_hit, refusal};
use crate::secret_mask::SecretSet;
use crate::send_gateway::Job;
use crate::send_gateway_guard::{Filled, Load, fill_in, load_of};
use crate::send_gateway_hooks::chain_of;
use crate::send_gateway_parts::Stop;
use crate::send_gateway_types::{QuestionPurpose, SendContext, SendQuestion};
use crate::send_question_details::{SendDetails, capture_lines, details};
use crate::send_record::MaskedSendRecord;
use crate::send_record_request::template_url;
use crate::send_target::load_target;
use crate::wire_request_guesses::{HookSources, guess_handed_over, guess_in_resolved, guess_made_by_hooks};
use anyhow::Result;

pub(crate) struct Decision {
    /// `Allow` or `Ask`.
    pub access: Access,
    /// Every secret of the workspace, for agents.
    pub known: Option<SecretSet>,
}

fn guess_in(job: &Job, known: &SecretSet, inline: Option<&RequestDoc>) -> Option<String> {
    let base_url = job.target.inherited.base_url.as_ref().map_or("", |base| base.value.trim_end_matches('/'));
    guessed_secret(job.doc, job.scope, known, Supplied { inline, base_url })
}

fn guess_in_request(job: &Job, known: &SecretSet) -> Option<String> {
    guess_in(job, known, job.target.inline.as_ref())
}

/// What the policy says about the caller, and whether an agent wrote a secret's value out.
pub(crate) fn decide(job: &Job, environment: Option<&str>) -> Result<Decision, Stop> {
    let caller = job.caller;
    let access = match &job.target.environment {
        Some(env) => env.policy.access(caller, env.production),
        None => CallerPolicy::default().access(caller, false),
    };
    if access == Access::Deny {
        let name = environment.map_or_else(|| "(no environment)".to_string(), |n| format!("\"{n}\""));
        return Err(Stop::Denied(format!("Denied: the policy of environment {name} does not let {caller} send requests")));
    }
    if job.doc.captures.iter().filter(|c| c.is_active()).count() > MAX_CAPTURES {
        return Err(Stop::Failed(format!("a request can have at most {MAX_CAPTURES} captures")));
    }
    if caller.is_agent() && job.doc.assertions.iter().filter(|a| a.enabled).count() > MAX_AGENT_ASSERTIONS {
        return Err(Stop::Denied(format!("Denied: an agent can send a request with at most {MAX_AGENT_ASSERTIONS} assertions")));
    }
    if caller.is_agent() && !has_room(&job.ctx.workspace) {
        return Err(Stop::Denied("Denied: too many captured values and cookies of agents have to be kept hidden. The user can restart the app to go on".to_string()));
    }
    // An agent refers to secrets by name; a value written out is a guess, of any collection.
    let known = caller.is_agent().then(|| workspace_secrets(&job.ctx.workspace)).transpose();
    let known = known.map_err(|_| Stop::Failed("the secrets of the workspace could not be read, so nothing was sent".to_string()))?;
    if let Some(known) = &known
        && let Some(name) = guess_in_request(job, known)
    {
        let collection = collection_of_secret(&job.ctx.workspace, &name, |secrets| guess_in_request(job, secrets));
        let left = note_hit(&job.ctx.workspace, caller, HitSecret::of(known, &name, collection.as_deref()));
        return Err(Stop::Denied(refusal(left, None)));
    }
    Ok(Decision { access, known })
}

/// Every check after `decide` that finds a guess ends here: it counts, and the record keeps nothing that a mask touched.
/// `caller` is an agent, since only then the secrets of the workspace are known.
fn refuse(ctx: &SendContext, doc: &RequestDoc, caller: Caller, known: &SecretSet, name: &str, record: &mut MaskedSendRecord) -> Stop {
    let left = note_hit(&ctx.workspace, caller, HitSecret::of(known, name, None));
    record.describe_refused(doc);
    Stop::Denied(refusal(left, None))
}

/// The commands of the send gave the values `new`, which nobody knew when `decide` looked at the text of the agent; `known`
/// gets them. Nor did anybody know them when the request was saved, so a saved text counts here like one of the call: an
/// agent could have written a guess down and would read from the masked echo that it was right.
pub(crate) fn refuse_late_guess(job: &Job, known: &mut SecretSet, new: &[(String, String)], record: &mut MaskedSendRecord) -> Result<(), Stop> {
    let before = known.clone();
    new.iter().for_each(|(name, value)| known.add(name, value));
    let guess = guess_in_request(job, known).or_else(|| guess_in(job, &known.unknown_to(&before), Some(job.doc)));
    guess.map_or(Ok(()), |name| Err(refuse(job.ctx, job.doc, job.caller, known, &name, record)))
}

/// `real` is the request as it goes out. Before anybody is asked about it and before the record describes it.
pub(crate) fn refuse_guess_on_the_wire(job: &Job, real: &ResolvedRequest, known: Option<&SecretSet>, record: &mut MaskedSendRecord) -> Result<(), Stop> {
    let Some(known) = known else { return Ok(()) };
    guess_in_resolved(job.doc, job.scope, real, known).map_or(Ok(()), |name| Err(refuse(job.ctx, job.doc, job.caller, known, &name, record)))
}

/// `after` is the request the hooks before the send made of `before`; `named` the secrets as they were given to them.
pub(crate) fn refuse_guess_of_hooks(job: &Job, trail: &HookTrail, before: &HookRequest, after: &HookRequest, known: &SecretSet, named: impl FnOnce() -> SecretSet, record: &mut MaskedSendRecord) -> Result<(), Stop> {
    let scripts: Vec<String> = job.target.hooks.before.iter().map(|hook| hook.script.clone()).collect();
    let guess = guess_made_by_hooks(job.doc, job.scope, &HookSources { reads: &trail.reads(), answers: &trail.answers, scripts: &scripts }, (before, after), known, named);
    guess.map_or(Ok(()), |name| Err(refuse(job.ctx, job.doc, job.caller, known, &name, record)))
}

/// Name of a secret in what an agent is about to read of the hooks, which none of them read. Masked, it would tell the
/// agent that its guess was right.
pub(crate) fn guess_in_output(job: &Job, trail: &HookTrail, known: &SecretSet, named: impl FnOnce() -> SecretSet) -> Option<String> {
    let hooks = &job.target.hooks;
    let scripts: Vec<String> = hooks.before.iter().chain(&hooks.after).map(|hook| hook.script.clone()).collect();
    guess_handed_over(job.doc, job.scope, &HookSources { reads: &trail.reads(), answers: &trail.answers, scripts: &scripts }, &trail.agents.texts(), known, named)
}

/// Before the request goes out: the hooks before it have run.
pub(crate) fn refuse_guess_in_output(job: &Job, trail: &HookTrail, known: &SecretSet, named: impl FnOnce() -> SecretSet, record: &mut MaskedSendRecord) -> Result<(), Stop> {
    guess_in_output(job, trail, known, named).map_or(Ok(()), |name| Err(refuse(job.ctx, job.doc, job.caller, known, &name, record)))
}

pub(crate) fn question(job: &Job, collection: Option<String>, environment: Option<String>, item_path: Option<String>, filled: &Filled, load: &Load, purpose: QuestionPurpose) -> SendQuestion {
    let shown = filled.shown.as_ref();
    SendQuestion {
        caller: job.caller,
        client: job.ctx.client(job.caller),
        project: ProjectRef::of(&job.ctx.workspace).masked(&filled.mask),
        method: filled.mask.mask(shown.map_or(&job.doc.method, |shown| &shown.method)),
        url: template_url(job.doc, &filled.mask),
        environment_remark: job.ctx.environments.remark(collection.as_deref(), environment.as_deref()).map(|remark| filled.mask.mask(&remark)),
        collection,
        environment,
        item_path,
        details: SendDetails { sent_by: job.ctx.from_hook.as_ref().map(|from| filled.mask.mask(&from.sent_by())), hooks: job.target.hooks.names(), body_is_estimate: job.target.commands.body_is_open(&filled.real), hidden_files: filled.hidden_files.clone(), client_certificate: load.client_certificate.clone(), captures: capture_lines(&job.doc.captures, &filled.mask), ..details(&filled.real, shown, job.scope, &filled.mask, load.secrets.clone(), &load.cookies) },
        purpose,
        fingerprint: fingerprint_of_send(job, filled),
    }
}

/// The question about sending `planned` as `caller`, without asking or sending.
pub(crate) fn question_for(ctx: &SendContext, planned: &PlannedRequest, environment: Option<&str>, caller: Caller, purpose: QuestionPurpose) -> Result<SendQuestion> {
    let PlannedRequest { path, doc, inherited, .. } = planned;
    let ctx = SendContext { inherited: Some(inherited.clone()), ..ctx.clone() };
    let mut target = load_target(&ctx, Some(path.collection()), Some(path), environment)?;
    target.hooks = chain_of(&ctx, &target, path.collection(), Some(path), doc, caller)?;
    let job = Job { ctx: &ctx, doc: &target.inherited.apply(doc), scope: &target.inherited.scope(target.environment.as_ref()), target: &target, caller };
    let mut filled = fill_in(&job).map_err(Stop::error)?;
    std::mem::replace(&mut filled.files, Ok(None)).map_err(Stop::error)?;
    let load = load_of(&job, &filled, environment).map_err(Stop::error)?;
    Ok(question(&job, Some(path.collection().to_string()), environment.map(String::from), Some(path.as_str().to_string()), &filled, &load, purpose))
}
