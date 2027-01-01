//! The last steps of `send_gateway`: `exchange`, the wire itself, and `receive`, which stores the cookies the
//! answer brought, reads its captures and records it.

use crate::caller_policy::Caller;
use crate::egress_guard::url_allowed;
use crate::hook_run_note::HookTrail;
use crate::http_request_sender::{ResolvedRequest, ResponseData, send_request_with};
use crate::literal_request_secrets::secrets_in_saved_texts;
use crate::response_value_reading::read_values;
use crate::response_values::ResponseValues;
use crate::secret_guess_guard::{HitSecret, RESPONSE_WITHHELD, note_hit};
use crate::secret_mask::SecretSet;
use crate::send_gateway::Job;
use crate::send_gateway_automation::{apply_captures, check_assertions};
use crate::send_gateway_guard::{Guarded, Load};
use crate::send_gateway_parts::{Stop, timeout_of};
use crate::send_gateway_policy::guess_in_output;
use crate::send_record::MaskedSendRecord;
use anyhow::Result;
use reqwest::Url;
use std::collections::BTreeSet;

/// What came back over the wire. Nothing of it is stored or recorded yet.
pub(crate) struct Exchanged {
    result: Result<ResponseData>,
    /// What failed took time as well; an answer brings its own, more exact number.
    duration_ms: u64,
}

impl Exchanged {
    pub fn status(&self) -> Option<u16> {
        self.result.as_ref().ok().map(|response| response.status)
    }

    pub fn response_mut(&mut self) -> Option<&mut ResponseData> {
        self.result.as_mut().ok()
    }

    /// Whether nobody but the user may see the answer (`receive`). Then what a hook says about it is hidden too, and it
    /// must not be dropped for another one.
    pub fn is_withheld(&mut self, job: &Job, guarded: &Guarded, mask: &SecretSet, known: Option<&SecretSet>) -> bool {
        let Some(response) = self.response_mut() else { return false };
        known.into_iter().chain([mask]).for_each(|secrets| response.check_charset(secrets));
        response.text_withheld || known.is_some_and(|known| guess_in_answer(job, guarded, response, known).is_some())
    }
}

/// The wire, and nothing else.
pub(crate) fn exchange(job: &Job, real: &ResolvedRequest, guarded: &Guarded) -> Exchanged {
    let started = std::time::Instant::now();
    let result = send_request_with(real, timeout_of(real, job.ctx.timeout, job.caller), &guarded.options);
    Exchanged { result, duration_ms: started.elapsed().as_millis() as u64 }
}

/// Takes the answer in: cookies, captures, the record and the assertions.
#[allow(clippy::too_many_arguments)]
pub(crate) fn receive(job: &Job, exchanged: Exchanged, mut mask: SecretSet, real: &ResolvedRequest, load: &Load, guarded: &Guarded, known: Option<SecretSet>, record: &mut MaskedSendRecord, hooks: &mut HookTrail) -> Result<ResponseData, Stop> {
    load.session.mask_received(&mut mask);
    // A jar that cannot be written must not hide the answer; the next request simply lacks it.
    let cookies = load.session.to_store();
    let in_run = job.ctx.run.as_ref().is_some_and(|run| run.store_cookies(&cookies));
    let kept = job.target.cookies.as_ref().filter(|_| !in_run).map_or(Ok(()), |jar| jar.store(record.environment.as_deref(), &cookies));
    record.duration_ms = exchanged.duration_ms;
    let mut response = exchanged.result.map_err(|error| Stop::after(&error, mask.mask(&format!("{error:#}"))))?;
    record.error = kept.err().map(|e| format!("the cookies of this response were not kept: {e:#}"));
    if response.stream_cut {
        record.error.get_or_insert_with(|| "the event stream had not ended; only what came until then was read".into());
    }
    // Before anything reads the text of the body.
    known.iter().chain([&mask]).for_each(|secrets| response.check_charset(secrets));
    let guessed = known.as_ref().and_then(|known| guess_in_answer(job, guarded, &response, known));
    // Captured values are hidden in the very answer they come from.
    apply_captures(job, real, load, &response, &mut mask, record, guessed.is_some());
    let waiting = hooks.waiting_writes(&mask);
    // Written by a hook: the request may hold the value as well.
    if !hooks.written.is_empty() {
        record.hide(&mask);
    }
    record.captures.extend(waiting);
    response.check_charset(&mask);
    record.answered(&response, &mask);
    // Now `mask` knows everything this answer may not tell.
    read_values(job, &ResponseValues::new(&response, Vec::new()), &mask, record, guessed.is_some());
    record.hooks = hooks.notes(&mask, guessed.is_some() || response.text_withheld);
    if let Some(known) = &known {
        note_for_agent(job, &response, known, &mask, guessed.is_some(), record, hooks);
    }
    if let Some(name) = &guessed {
        // Only a known secret can have been found.
        note_hit(&job.ctx.workspace, job.caller, HitSecret::of(known.as_ref().unwrap_or(&mask), name, None));
        record.withhold_response(RESPONSE_WITHHELD);
    }
    check_assertions(job, load, &response, &mask, known.as_ref(), record, guessed.map(|_| RESPONSE_WITHHELD));
    // The user's own view shows the bytes as they are.
    response.text_withheld &= job.caller != Caller::User;
    Ok(response)
}

/// What the agent reads of the hooks. A script saw the answer as it came, the agent sees `record`.
fn note_for_agent(job: &Job, response: &ResponseData, known: &SecretSet, mask: &SecretSet, guessed: bool, record: &mut MaskedSendRecord, hooks: &mut HookTrail) {
    let body = mask.readable_text(response);
    let same = body.is_some() && record.response_body.as_deref() == body.as_deref() && !record.response_truncated && record.response_headers == response.headers;
    if guessed || response.text_withheld {
        hooks.agents.close_answer();
    } else if !same {
        hooks.agents.close();
    }
    let named = || {
        let mut all = mask.clone();
        all.merge(known.clone());
        all
    };
    if let Some(name) = guess_in_output(job, hooks, known, &named) {
        note_hit(&job.ctx.workspace, job.caller, HitSecret::of(known, &name, None));
        hooks.agents.hide_all();
    }
    record.hooks_for_agent = hooks.view_for_agents(&job.target.hooks, named());
}

/// A server that decodes what it is sent would turn the mask into an answer to guesses.
fn guess_in_answer(job: &Job, guarded: &Guarded, response: &ResponseData, known: &SecretSet) -> Option<String> {
    let trusted = guarded.checked || Url::parse(&response.final_url).is_ok_and(|url| url_allowed(&url, &job.target.allowed_hosts));
    if trusted {
        return None;
    }
    secret_in_response(response, known, &BTreeSet::new())?;
    // What the request holds in a saved text or a visible variable may come back: hidden, but nobody guessed it.
    secret_in_response(response, known, &secrets_in_saved_texts(job.doc, job.scope, known))
}

fn secret_in_response(response: &ResponseData, known: &SecretSet, sent: &BTreeSet<u64>) -> Option<String> {
    let texts = response.headers.iter().flat_map(|(name, value)| [name.as_str(), value.as_str()]);
    let bodies = response.all_readings();
    texts.chain(bodies.iter().map(|body| body.as_ref())).find_map(|text| known.find_declared(text, sent)).map(String::from)
}
