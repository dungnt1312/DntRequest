//! The step of `send_gateway` after the wire: reads the captures of an answer, hides their values
//! before anything about the answer is recorded, keeps them, and checks the assertions.

use crate::agent_approval_defaults::ApprovalPlace;
use crate::approvals_let_through::{AllowedAction, note_allowed_action};
use crate::caller_policy::Caller;
use crate::capture_approvals::confirm_keys_of;
use crate::capture_yes_key::{capture_key, has_yes};
use crate::captured_values::{CapturedField, Keeper, Place, address_of, kept_values, remember_fields};
use crate::cookie_session::mask_name;
use crate::egress_guard::url_allowed;
use crate::folder_settings::Inherited;
use crate::http_request_sender::{ResolvedRequest, ResponseData};
use crate::item_path::ItemPath;
use crate::request_assertions::ExpectedValues;
use crate::request_captures::{Capture, CaptureResult, CaptureScope, KnownValues};
use crate::request_destination::Destination;
use crate::response_values::ResponseValues;
use crate::secret_mask::SecretSet;
use crate::readable_captured_value::ReadableTexts;
use crate::secret_variable_store::{store_secret, store_visible};
use crate::send_gateway::Job;
use crate::send_gateway_guard::Load;
use crate::send_record::MaskedSendRecord;
use crate::secret_guess_guard::{GUESS_LOCKED, GUESS_REFUSED, HitSecret, note_candidate, note_hit};
use crate::send_record_request::{vars_with_names, vars_without_secrets};
use anyhow::{Result, anyhow, ensure};
use reqwest::Url;

struct Taken<'a> {
    capture: &'a Capture,
    /// With the reason why it is kept visible, if it is no secret (`ReadableTexts`).
    value: Result<(String, Option<&'static str>)>,
}

/// Values behind the `{{names}}` a regex sees.
fn values_by_name(job: &Job, collection: Option<&str>, response: &ResponseValues) -> KnownValues {
    let secrets = job.scope.variables.iter().filter(|v| v.secret).map(|v| (v.key.trim().to_string(), v.value.clone()));
    let cookies = response.cookies().iter().map(|(name, value)| (mask_name(name), value.clone()));
    let mut values = KnownValues::new();
    for (name, value) in kept_values(&job.ctx.workspace, collection).into_iter().chain(secrets).chain(cookies).filter(|(_, value)| !value.is_empty()) {
        values.entry(name).or_default().insert(value);
    }
    values
}

/// Reads the captures and adds their values to `mask`; also those of fields captured earlier, which
/// the request at hand may not mention.
fn take<'a>(job: &'a Job, collection: Option<&str>, address: &str, response: &ResponseValues, mask: &mut SecretSet) -> Vec<Taken<'a>> {
    let mut values = values_by_name(job, collection, response);
    let own: Vec<&Capture> = job.doc.captures.iter().filter(|c| c.is_active()).collect();
    let readable = ReadableTexts::of(job);
    let mut read = |capture: &Capture, mask: &mut SecretSet, is_own: bool| {
        let value = capture.read(response, mask, &values).and_then(|value| {
            let visible = if is_own { readable.why_visible(capture, address, &value, mask)? } else { readable.show_again(&value) };
            Ok((value, visible))
        });
        if let Ok((value, None)) = &value {
            mask.add(capture.into.trim(), value);
            values.entry(capture.into.trim().to_string()).or_default().insert(value.clone());
        }
        value
    };
    for field in job.target.captured_fields.iter().filter(|f| f.address == address && !own.contains(&&f.capture)) {
        let _ = read(&field.capture, mask, false);
    }
    // Whole fields first, so that no regex sees a value another capture keeps.
    let mut taken: Vec<Option<Taken>> = own.iter().map(|_| None).collect();
    for with_regex in [false, true] {
        for (slot, &capture) in taken.iter_mut().zip(&own).filter(|(_, c)| c.regex.is_empty() != with_regex) {
            *slot = Some(Taken { capture, value: read(capture, mask, true) });
        }
    }
    taken.into_iter().flatten().collect()
}

/// Whether it stands in the user's own editor, apart from what the editor was told to wait for: that counts only where it
/// goes to a confirmed address all the same.
fn is_the_users_own(job: &Job, capture: &Capture) -> bool {
    job.caller == Caller::User && job.ctx.unconfirmed_captures.as_ref().is_some_and(|waiting| !waiting.contains(capture))
}

/// See `capture_approvals`.
fn is_confirmed(job: &Job, record: &MaskedSendRecord, capture: &Capture) -> Result<bool> {
    // With the variables of a run: one of them may be the address.
    let destination = Destination::of(job.doc, &job.target.inherited, job.scope, record.environment.as_deref());
    let confirmed = &job.target.confirmed_captures;
    if !has_yes(confirmed, job.doc, capture, &destination) {
        return Ok(false);
    }
    let key = capture_key(job.doc, capture, &destination);
    // The yes of an older version, to all of this request: from now on it counts as one of today's.
    if let Some(collection) = record.collection.as_deref().filter(|_| !confirmed.contains(&key)) {
        confirm_keys_of(&job.ctx.workspace, collection, vec![key])?;
    }
    Ok(true)
}

/// Whether the setting "Agent approvals" stands in for the missing yes. What the chat has only staged is not applied yet, so
/// it gets no value either.
fn is_let_through(job: &Job, record: &MaskedSendRecord, capture: &Capture) -> bool {
    let path = record.item_path.as_deref().and_then(|path| ItemPath::parse(path).ok());
    if !job.target.approval_defaults.let_through(&ApprovalPlace::captures(path.as_ref())) {
        return false;
    }
    let Some(path) = path.filter(|_| job.ctx.definitions.is_some()) else { return true };
    let as_applied = || {
        let (ws, scope) = (&job.ctx.workspace, job.scope);
        let (doc, inherited) = (ws.read_request(&path)?, Inherited::of_request(ws, &path)?);
        let environment = record.environment.as_deref();
        let goes = Destination::of(&inherited.apply(&doc), &inherited, scope, environment) == Destination::of(job.doc, &job.target.inherited, scope, environment);
        anyhow::Ok(goes && doc.captures.contains(capture))
    };
    as_applied().unwrap_or(false)
}

/// A capture of a request in no file stands in no list.
fn note_unsaved(job: &Job, record: &MaskedSendRecord, name: &str) {
    if let Some(collection) = record.collection.clone().filter(|_| record.item_path.is_none()) {
        let shown_place = crate::approvals_inbox::place_of(&collection, record.environment.as_deref());
        let action = AllowedAction { place: ApprovalPlace::captures(None), what: format!("Capture into {name}"), shown_place, why: "The request is not saved, so it is not listed.".into(), caller: job.caller, client: job.ctx.client(job.caller), in_call: false, collection };
        note_allowed_action(&job.ctx.workspace, action);
    }
}

/// Whether a redirect led from the address of a yes to a server that is not one of the collection's. The yes says nothing about
/// it, and an edit of the query or body, which asks nobody, may be what leads there.
fn answered_by_another_server(asked: &str, answered: &str, allowed_hosts: &[String]) -> bool {
    let (Ok(asked), Ok(answered)) = (Url::parse(asked), Url::parse(answered)) else { return true };
    let default_ports = asked.port().is_none() && answered.port().is_none();
    let only_added_tls = asked.scheme() == "http" && answered.scheme() == "https" && default_ports && asked.host_str() == answered.host_str();
    asked.origin() != answered.origin() && !only_added_tls && !url_allowed(&answered, allowed_hosts)
}

/// Why a value was left out on purpose.
struct LeftOut {
    why: String,
    needs_confirmation: bool,
}

/// `elsewhere`: see `answered_by_another_server`; `visible`: it is no secret.
fn store(job: &Job, record: &MaskedSendRecord, capture: &Capture, value: &str, elsewhere: bool, visible: bool) -> Result<Option<LeftOut>> {
    let name = capture.into.trim();
    if capture.scope == CaptureScope::Run {
        if let Some(run) = &job.ctx.run {
            if visible { run.set_visible(name, value) } else { run.set(name, value) }
        }
        return Ok(None);
    }
    ensure!(record.collection.is_some() && record.environment.is_some(), "no environment is selected, so \"{name}\" was not kept");
    if job.target.commands.names().iter().any(|own| own == name) {
        return Err(anyhow!("\"{name}\" gets its value from a command, so no response is kept in it"));
    }
    let own = is_the_users_own(job, capture);
    let confirmed = own || is_confirmed(job, record, capture)?;
    if !confirmed && !is_let_through(job, record, capture) {
        let why = format!("\"{name}\" was not kept: the user has not confirmed this capture for this request and address yet (Captures section of the request)");
        return Ok(Some(LeftOut { why, needs_confirmation: true }));
    }
    if !own && elsewhere {
        let why = format!("\"{name}\" was not kept: a redirect led to another server, which is not an allowed host of the collection");
        return Ok(Some(LeftOut { why, needs_confirmation: false }));
    }
    let left_out = if visible {
        store_visible(job.ctx, job.caller, record, name, value)?;
        None
    } else {
        store_secret(job.ctx, job.caller, record, name, value)?
    };
    if !confirmed && left_out.is_none() {
        note_unsaved(job, record, name);
    }
    Ok(left_out.map(|why| LeftOut { why, needs_confirmation: false }))
}

fn place<'a>(job: &'a Job, record: &'a MaskedSendRecord) -> Place<'a> {
    Place { ws: &job.ctx.workspace, collection: record.collection.as_deref(), keeper: Keeper::of(job.caller) }
}

/// Before the answer is recorded. From here on `mask` hides what was captured; with `withheld` the
/// values are hidden but not kept.
pub(crate) fn apply_captures(job: &Job, real: &ResolvedRequest, load: &Load, response: &ResponseData, mask: &mut SecretSet, record: &mut MaskedSendRecord, withheld: bool) {
    let ws = &job.ctx.workspace;
    let values = ResponseValues::new(response, load.session.received_cookies());
    if job.ctx.run.as_ref().is_some_and(|run| run.cookies().is_some()) {
        values.cookies().iter().for_each(|(name, value)| place(job, record).keep_cookie(name, value));
    }
    let address = address_of(&real.method, &real.url);
    let elsewhere = answered_by_another_server(&real.url, &response.final_url, &job.target.allowed_hosts);
    let mut fields = Vec::new();
    // What an agent makes up for one inline send says nothing about the field.
    let rules_last = !job.caller.is_agent() || record.item_path.is_some();
    for Taken { capture, value } in take(job, record.collection.clone().as_deref(), &address, &values, mask) {
        let why_visible = value.as_ref().ok().and_then(|(_, why)| *why);
        let visible = why_visible.is_some();
        let kept = value.and_then(|(value, _)| {
            if !visible {
                place(job, record).keep_value(capture.into.trim(), &value);
            }
            ensure!(!withheld, "the response was withheld");
            if !visible && rules_last && !capture.takes_whole_body() {
                fields.push(CapturedField { address: address.clone(), capture: capture.clone(), after_removal: false });
            }
            store(job, record, capture, &value, elsewhere, visible)
        });
        let (left_out, error) = match kept {
            Ok(left_out) => (left_out, None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let needs_confirmation = left_out.as_ref().is_some_and(|left_out| left_out.needs_confirmation);
        let note = why_visible.filter(|_| error.is_none() && left_out.is_none()).map(String::from);
        let warning = left_out.map(|left_out| left_out.why);
        let shown = |text: Option<String>| text.map(|text| mask.mask(&text));
        record.captures.push(CaptureResult { into: mask.mask(capture.into.trim()), scope: capture.scope, error: shown(error), warning: shown(warning), note, needs_confirmation, by_hook: false });
    }
    if !record.captures.is_empty() {
        record.hide(mask);
    }
    // One that is only staged has nowhere to note them.
    if job.target.folder.is_some()
        && let Some(collection) = &record.collection
        && let Err(error) = remember_fields(ws, collection, fields.into_iter().filter(|f| !job.target.captured_fields.contains(f)).collect())
    {
        record.error = Some(format!("the captured fields could not be noted: {error:#}"));
    }
}

/// `known`: for agents, the secrets the request was checked for before it went out. `withheld` = why nobody may see the answer.
pub(crate) fn check_assertions(job: &Job, load: &Load, response: &ResponseData, mask: &SecretSet, known: Option<&SecretSet>, record: &mut MaskedSendRecord, withheld: Option<&str>) {
    let values = ResponseValues::new(response, load.session.received_cookies());
    let (real, named, bare) = (job.scope.vars(), vars_with_names(job.scope, |name| format!("{{{{{name}}}}}")), vars_without_secrets(job.scope));
    let expected = ExpectedValues { real: &real, named: &named, bare: &bare };
    let assertions = || job.doc.assertions.iter().filter(|a| a.enabled);
    if let Some(why) = withheld {
        record.tests = assertions().map(|a| a.withheld(mask, why)).collect();
        return;
    }
    let (ws, caller) = (&job.ctx.workspace, job.caller);
    // A value captured by this send was no secret yet when the request was checked. Which assertion
    // held it is not said.
    if let Some(known) = known
        && let Some(name) = assertions().find_map(|a| mask.find_new_guess(&a.written_out(&expected), known))
    {
        note_hit(ws, caller, HitSecret::of(mask, &name, None));
        record.tests = assertions().map(|a| a.refused(GUESS_REFUSED)).collect();
        return;
    }
    record.tests = assertions()
        .map(|assertion| {
            let told = caller.is_agent().then(|| assertion.comparison(&values, mask, &expected)).flatten();
            if told.is_some_and(|told| !note_candidate(ws, caller, HitSecret::of(mask, &told.secret, None), &told.candidate)) {
                return assertion.refused(GUESS_LOCKED);
            }
            assertion.check(&values, mask, &expected)
        })
        .collect();
}
