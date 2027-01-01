//! One send, step by step: `prepare` (policy, variables, egress guard, question), the commands of its command secrets,
//! the wire, and once more when a kept value of a command was refused.

use crate::agent_call_trail::{not_allowed, refusal_text};
use crate::caller_policy::{Access, Caller};
use crate::environment_store::Environment;
use crate::cookie_session::header_with_names;
use crate::event_stream_log::StreamWatch;
use crate::hook_run_note::HookTrail;
use crate::hook_send_budget::SendBudget;
use crate::hook_send_choice::NOT_IN_RUN;
use crate::http_request_sender::{ResolvedRequest, ResponseData};
use crate::request_model::{HTTP_METHODS, RequestDoc};
use crate::request_payload::RequestPayload;
use crate::secret_mask::SecretSet;
use crate::send_gateway::Job;
use crate::send_gateway_commands::{commands_of, ensure_not_in_address, fetch_commands};
use crate::send_gateway_guard::{Filled, Guarded, Load, fill_in, guard, load_of};
use crate::send_gateway_hooks::{MOVED, destination as hook_destination, given, run_after, run_before};
use crate::send_gateway_parts::{Stop, own_cookie, set_cookie_row};
use crate::send_gateway_policy::{Decision, decide, question, refuse_guess_on_the_wire, refuse_late_guess};
use crate::send_gateway_transfer::{exchange, receive};
use crate::send_gateway_types::{QuestionPurpose, SendContext};
use crate::send_record::MaskedSendRecord;
use crate::send_target::Target;
use crate::sent_echo::SentEcho;
use reqwest::Url;

/// A request with its variables filled in that may go where it goes.
pub(crate) struct Ready {
    pub filled: Filled,
    pub load: Load,
    pub guarded: Guarded,
    pub masked_body: Option<RequestPayload>,
    /// See `Filled::files`; hooks are followed by the same check.
    pub outside_file: Option<String>,
}

/// `known`: every secret of the workspace, for agents.
fn make_ready(job: &Job, known: Option<&SecretSet>, record: &mut MaskedSendRecord) -> Result<Ready, Stop> {
    let mut filled = fill_in(job)?;
    refuse_guess_on_the_wire(job, &filled.real, known, record)?;
    let masked_body = record.describe_shown(job.doc, job.scope, filled.shown.as_ref(), &filled.mask);
    let outside_file = std::mem::replace(&mut filled.files, Ok(None))?;
    let load = load_of(job, &filled, record.environment.as_deref())?;
    if !load.cookies.is_empty() {
        let header = header_with_names(own_cookie(&record.request_headers), &load.cookies);
        set_cookie_row(&mut record.request_headers, header);
    }
    let guarded = guard(job, &filled, &load, outside_file.clone())?;
    Ok(Ready { filled, load, guarded, masked_body, outside_file })
}

/// Everything before anything is sent or run: the policy, the checks and the user's answer.
fn prepare(job: &Job, commands: &[String], record: &mut MaskedSendRecord) -> Result<(Ready, Decision), Stop> {
    // Before the checks nothing tells an agent what a value-based mask found in its own text.
    match job.caller {
        Caller::User => record.describe_template(job.doc, &job.target.mask),
        _ => record.describe_refused(job.doc),
    }
    let decision = decide(job, record.environment.as_deref())?;
    ensure_not_in_address(job.doc, job.scope, commands)?;
    let ready = make_ready(job, decision.known.as_ref(), record)?;
    let of_hook = job.ctx.from_hook.is_some();
    // Nobody is there to ask. What a hook sends for a schedule must be a part of the approved run itself.
    let unattended_run = job.caller == Caller::Schedule && (job.ctx.run.is_some() || of_hook);
    // A hidden file never leaves without the user having read which one it is.
    if decision.access == Access::Ask || unattended_run || !ready.filled.hidden_files.is_empty() {
        let question = question(job, record.collection.clone(), record.environment.clone(), record.item_path.clone(), &ready.filled, &ready.load, QuestionPurpose::Send);
        // The user answers once for a whole run, but that says nothing about what a hook sends for an agent.
        let approved = job.ctx.run.as_ref().is_some_and(|run| run.is_approved(&question)) && (!of_hook || unattended_run);
        if !approved && unattended_run {
            let why = if of_hook { NOT_IN_RUN } else { "Denied: the address, proxy or secrets of this request are not those the run was started with" };
            return Err(Stop::Denied(why.into()));
        }
        if !approved && let Some(why) = not_allowed(|| (job.ctx.confirm_send)(&question)) {
            return Err(Stop::Denied(refusal_text("Denied: the send was not confirmed", why, job.caller)));
        }
    }
    Ok((ready, decision))
}

fn destination(request: &ResolvedRequest) -> (Option<String>, Option<String>) {
    let origin = |url: &str| Url::parse(url).ok().map(|url| url.origin().ascii_serialization());
    (origin(&request.url), request.proxy_url().and_then(origin))
}

/// The same request with the values `new` of its commands: every check once more, and it must still be what was allowed.
fn ready_with(job: &Job, record: &mut MaskedSendRecord, before: &Ready, new: Vec<(String, String)>, known: &mut Option<SecretSet>) -> Result<Ready, Stop> {
    if let Some(known) = known {
        refuse_late_guess(job, known, &new, record)?;
    }
    let ready = make_ready(job, known.as_ref(), record)?;
    if destination(&ready.filled.real) != destination(&before.filled.real) || ready.filled.hidden_files != before.filled.hidden_files {
        let so = if record.retried.is_some() { "it was not sent again" } else { "nothing was sent" };
        return Err(Stop::Failed(format!("the value of a command would change where this request goes, so {so}")));
    }
    Ok(ready)
}

/// The request made again from its template because a hook asked for it, with the values it has by now. Nobody is asked a
/// second time, so for everybody but the user it must go where the first one went.
fn ready_again(job: &Job, record: &mut MaskedSendRecord, before: &Ready, new: Vec<(String, String)>, known: &mut Option<SecretSet>) -> Result<Ready, Stop> {
    if let Some(known) = known {
        refuse_late_guess(job, known, &new, record)?;
    }
    let ready = make_ready(job, known.as_ref(), record)?;
    let place = |ready: &Ready| (hook_destination(&given(&ready.filled.real)), destination(&ready.filled.real), ready.load.client_certificate.clone());
    if job.caller != Caller::User && place(&ready) != place(before) {
        return Err(Stop::HookRefused(MOVED.into()));
    }
    if ready.filled.hidden_files != before.filled.hidden_files {
        return Err(Stop::Failed("a second try would send another hidden file, so it was not sent again".into()));
    }
    Ok(ready)
}

/// 401 and 403 say that the server did nothing. After any other status only a request that changes nothing goes out twice.
fn may_repeat(request: &ResolvedRequest, status: Option<u16>) -> bool {
    matches!(status, Some(401 | 403)) || ["GET", "HEAD", "OPTIONS", "TRACE"].iter().any(|method| request.method.eq_ignore_ascii_case(method))
}

/// Why `retry()` of a hook does not make the request go out once more; `None` = it does.
fn no_retry(budget: &SendBudget, request: &ResolvedRequest, status: Option<u16>, withheld: bool) -> Option<String> {
    if !budget.has_retry() {
        return Some("already retried once".into());
    }
    if withheld {
        return Some("not retried: the answer is withheld".into());
    }
    (!may_repeat(request, status)).then(|| format!("not retried: the server may have done what this {} asked for (only 401 and 403 say that it has not)", if HTTP_METHODS.contains(&request.method.as_str()) { &request.method } else { "request" }))
}

/// `doc` has everything it inherits written out; `scope` holds the variables it sees. The request goes over the wire twice
/// at most, whoever wants the second time.
pub(crate) fn attempt(ctx: &SendContext, doc: &RequestDoc, scope: &mut Environment, target: &mut Target, caller: Caller, record: &mut MaskedSendRecord, echo: Option<&mut Option<SentEcho>>) -> Result<ResponseData, Stop> {
    let by_user = caller == Caller::User;
    let commands = commands_of(doc, scope);
    let (mut ready, mut decision) = prepare(&Job { ctx, doc, scope, target, caller }, &commands, record)?;
    let new = fetch_commands(ctx, target, scope, &commands, by_user)?;
    if !new.is_empty() {
        ready = ready_with(&Job { ctx, doc, scope, target, caller }, record, &ready, new, &mut decision.known)?;
    }
    for name in &ctx.also_fetch {
        // Not needed for this request: whoever needs it finds that it is missing.
        let _ = fetch_commands(ctx, target, scope, std::slice::from_ref(name), by_user);
    }
    if let Some(name) = target.commands.stand_in_of(&ready.filled.real) {
        return Err(Stop::Failed(format!("the value of \"{name}\" is not known, so nothing was sent")));
    }
    let mut hooks = HookTrail::default();
    // What goes on the wire when hooks run; `ready` stays what was allowed.
    let mut hooked = run_before(ctx, doc, scope, target, caller, record, &ready, &mut decision.known, &mut hooks, false)?;
    let wire = hooked.as_ref().unwrap_or(&ready);
    let mut exchanged = exchange(&Job { ctx, doc, scope, target, caller }, &wire.filled.real, &wire.guarded);
    let status = exchanged.status();
    let used: Vec<String> = commands.iter().chain(&hooks.read).cloned().collect();
    // Also when the request is not repeated: the next send needs another value.
    let refused = target.commands.give_up_refused(&used, status);
    // `wire`: a hook may have made a POST of it.
    if !refused.is_empty() && may_repeat(&wire.filled.real, status) && hooks.budget.take_retry() {
        let names = refused.join(", ");
        // Stays there when no second request goes out.
        record.retried = Some(format!("sent once, the server answered {}; no new value for {names}", status.unwrap_or_default()));
        // That answer is dropped before anything of it is stored; what it set may still be repeated later.
        wire.load.session.mask_received(&mut target.mask);
        ctx.stream.iter().for_each(StreamWatch::restart);
        let new = fetch_commands(ctx, target, scope, &refused, by_user)?;
        ready = ready_with(&Job { ctx, doc, scope, target, caller }, record, &ready, new, &mut decision.known)?;
        hooks.restart();
        hooked = run_before(ctx, doc, scope, target, caller, record, &ready, &mut decision.known, &mut hooks, true)?;
        let wire = hooked.as_ref().unwrap_or(&ready);
        exchanged = exchange(&Job { ctx, doc, scope, target, caller }, &wire.filled.real, &wire.guarded);
        record.retried = Some(format!("retried after refreshing {names}"));
    }
    let mut wire = hooked.unwrap_or(ready);
    ctx.from_hook.iter().for_each(|from| from.note_carried(&wire.load.secrets));
    if !target.hooks.after.is_empty() {
        let withheld = exchanged.is_withheld(&Job { ctx, doc, scope, target, caller }, &wire.guarded, &wire.filled.mask, decision.known.as_ref());
        let status = exchanged.status();
        let no_retry = no_retry(&hooks.budget, &wire.filled.real, status, withheld);
        let by = run_after(ctx, doc, scope, target, caller, record, &mut wire.filled, &wire.load.secrets, &mut exchanged, &mut decision.known, &mut hooks, no_retry);
        if let Some(by) = by.filter(|_| hooks.budget.take_retry()) {
            hooks.agents.close_answer();
            let by = wire.filled.mask.mask(&by);
            record.retried = Some(format!("sent once, the server answered {}; {by} wanted a second try", status.unwrap_or_default()));
            record.hooks = hooks.notes(&wire.filled.mask, false);
            wire.load.session.mask_received(&mut target.mask);
            ctx.stream.iter().for_each(StreamWatch::restart);
            let new = fetch_commands(ctx, target, scope, &commands, by_user)?;
            let next = ready_again(&Job { ctx, doc, scope, target, caller }, record, &wire, new, &mut decision.known)?;
            wire = run_before(ctx, doc, scope, target, caller, record, &next, &mut decision.known, &mut hooks, true)?.unwrap_or(next);
            exchanged = exchange(&Job { ctx, doc, scope, target, caller }, &wire.filled.real, &wire.guarded);
            record.retried = Some(format!("retried by {by}"));
            let last = Some("already retried once".to_string());
            run_after(ctx, doc, scope, target, caller, record, &mut wire.filled, &wire.load.secrets, &mut exchanged, &mut decision.known, &mut hooks, last);
        }
    }
    let Ready { filled, load, guarded, masked_body, .. } = wire;
    let response = receive(&Job { ctx, doc, scope, target, caller }, exchanged, filled.mask, &filled.real, &load, &guarded, decision.known, record, &mut hooks)?;
    if let Some(echo) = echo {
        *echo = Some(SentEcho::new(&filled.real, record, &load.session, masked_body));
    }
    Ok(response)
}
