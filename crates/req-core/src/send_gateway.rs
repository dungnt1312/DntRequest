//! The one way to send a request: caller policy, then variables, then the egress guard, then the
//! user's yes where the policy asks for one, then the wire. It never returns or logs the resolved
//! request; the one exception is `sent_echo::send_for_user`, for the owner's own screen. Agents
//! must be given the record (or `record.response_view()`), never the raw `response`.

use crate::approvals_inbox_records::note_blocked_send;
use crate::caller_policy::Caller;
use crate::captured_values::mask_kept;
use crate::environment_store::Environment;
use crate::item_path::ItemPath;
use crate::oauth2_run_token::ensure_token;
use crate::request_model::RequestDoc;
use crate::send_gateway_attempt::attempt;
use crate::send_gateway_hooks::plan_hooks;
use crate::send_gateway_parts::Stop;
use crate::send_log::log_record;
use crate::send_record::MaskedSendRecord;
use crate::send_target::{Target, load_target};
use crate::sent_echo::SentEcho;
use crate::staged_environments::is_only_staged;

pub use crate::send_gateway_types::{ConfirmSend, QuestionPurpose, RunLine, SendContext, SendOutcome, SendQuestion};
pub use crate::send_question_details::SendDetails;

/// `environment` belongs to `collection`; `None` sends without variables.
pub fn send(ctx: &SendContext, doc: &RequestDoc, collection: Option<&str>, environment: Option<&str>, caller: Caller) -> SendOutcome {
    dispatch(ctx, doc, collection, None, environment, caller, None)
}

/// Like `send` for a saved request: the collection comes from its path, which is recorded.
pub fn send_saved(ctx: &SendContext, path: &ItemPath, doc: &RequestDoc, environment: Option<&str>, caller: Caller) -> SendOutcome {
    let collection = path.parent().map(|_| path.collection());
    dispatch(ctx, doc, collection, Some(path), environment, caller, None)
}

/// Whether `doc` is what the file at `path` says. Its timeout may be another one: a call can set it.
fn is_saved(ctx: &SendContext, path: Option<&ItemPath>, doc: &RequestDoc) -> bool {
    let saved = path.and_then(|path| ctx.definitions.as_ref().unwrap_or(&ctx.workspace).read_request(path).ok());
    saved.is_some_and(|mut saved| {
        saved.settings.timeout_seconds = doc.settings.timeout_seconds;
        saved == *doc
    })
}

/// Sends and appends the one log row of this outcome, after those of the requests its hooks sent.
#[allow(clippy::too_many_arguments)]
pub(crate) fn dispatch(ctx: &SendContext, doc: &RequestDoc, collection: Option<&str>, path: Option<&ItemPath>, environment: Option<&str>, caller: Caller, echo: Option<&mut Option<SentEcho>>) -> SendOutcome {
    let mut record = Box::new(MaskedSendRecord::new(caller, collection, environment));
    record.item_path = path.map(|p| p.as_str().to_string());
    record.run_id = ctx.run.as_ref().map(|run| run.id.clone());
    let (mut outcome, target) = match load_target(ctx, collection, path, environment) {
        Ok(mut target) => {
            let doc_as_sent = target.inherited.apply(doc);
            let inline = (caller.is_agent() && !is_saved(ctx, path, doc)).then(|| doc.clone());
            target.inline = inline.clone();
            let planned = plan_hooks(ctx, &mut target, collection, path, doc, caller);
            // A hook that waits stops everything, also the request for a new token.
            let renew = || if planned.is_ok() { ensure_token(ctx, &target, collection, environment, &doc_as_sent, caller) } else { Ok(false) };
            let renewed = renew().and_then(|renewed| {
                if renewed {
                    let hooks = std::mem::take(&mut target.hooks);
                    target = Target { hooks, inline, ..load_target(ctx, collection, path, environment)? };
                }
                let mut scope = target.scope_for(ctx.run.as_deref())?;
                ctx.from_hook.iter().for_each(|from| from.prepare(&mut target, &mut scope));
                Ok(scope)
            });
            let result = match (planned, renewed) {
                (Err(stop), _) => {
                    match caller {
                        Caller::User => record.describe_template(doc, &target.mask),
                        _ => record.describe_refused(doc),
                    }
                    Err(stop)
                }
                (_, Ok(mut scope)) => attempt(ctx, &doc_as_sent, &mut scope, &mut target, caller, &mut record, echo),
                (_, Err(error)) => {
                    record.describe_refused(doc);
                    Err(Stop::after(&error, format!("{error:#}")))
                }
            };
            let outcome = match result {
                Ok(response) => SendOutcome::Sent { response, record },
                Err(stop) => {
                    if let Stop::Blocked { reason, add_host, secrets } = &stop
                        && !is_only_staged(&ctx.workspace, ctx.definitions.as_ref(), collection)
                    {
                        // Only a reminder for the user: the caller has its answer, and the log has the row.
                        let _ = note_blocked_send(&ctx.workspace, &record, ctx.caller_detail.as_deref(), reason, add_host.as_deref(), secrets);
                    }
                    stop.outcome(record)
                }
            };
            (outcome, target)
        }
        Err(error) => {
            // Without the store there is nothing to mask with.
            record.describe_refused(doc);
            (Stop::Failed(format!("{error:#}")).outcome(record), Default::default())
        }
    };
    let Target { mut mask, sent_by_hooks, capture, .. } = target;
    outcome.record_mut().send_id = sent_by_hooks.send_id;
    let row = log_record(outcome.record(), ctx, capture);
    if let Some(from) = &ctx.from_hook {
        from.take_row(row);
    } else if let Some(log) = &ctx.log {
        if !sent_by_hooks.rows.is_empty() {
            mask_kept(&ctx.workspace, &mut mask);
        }
        for mut child in sent_by_hooks.rows {
            child.hide(&mask);
            log.append_for(child, None);
        }
        log.append_for(row, ctx.sent.clone());
    }
    outcome
}

/// One send. `doc` has everything it inherits written out; `scope` holds the variables it sees
/// (those of its folders hide environment ones and are never secret).
pub(crate) struct Job<'a> {
    pub ctx: &'a SendContext,
    pub doc: &'a RequestDoc,
    pub scope: &'a Environment,
    pub target: &'a Target,
    pub caller: Caller,
}
