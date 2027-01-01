//! `send` of a hook: another saved request of the same collection, sent for the send the hook belongs to. It goes through
//! the whole gateway as the same caller in the same environment, so it may do no more than that caller may, and what the
//! hooks have read counts as part of it. Its own hooks do not run, which also ends any loop; in a run it is not sent while one
//! of them waits for the user.

use crate::captured_values::{Keeper, Place, mask_kept};
use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_store::{EnvVar, Environment};
use crate::hook_engine_types::{HookError, HookReads, HookRefusal, HookReply, HookResponse};
use crate::hook_gateway_host::{GatewayHost, put_secret};
use crate::hook_send_choice::Chosen;
use crate::http_request_sender::ResponseData;
use crate::request_captures::CaptureScope;
use crate::request_log_record::LogRecord;
use crate::run_scope::new_send_id;
use crate::secret_guess_guard::RESPONSE_WITHHELD;
use crate::secret_mask::SecretSet;
use crate::send_gateway::{SendContext, SendOutcome, dispatch};
use crate::send_gateway_hooks::{answer_for_script, secrets_read};
use crate::send_record::{MaskedSendRecord, SendResult};
use crate::send_target::Target;
use crate::trusted_collection_store::TrustedCollection;
use crate::variable_substitution::{ensure_own_name, ensure_variable_name};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

const MAX_SENT_VALUE: usize = 1 << 20;

/// What a send of a hook knows of the one it belongs to. Holds real values, so it has no `Debug`.
pub(crate) struct FromHook {
    /// `collection before`
    hook: String,
    /// `shop/orders`
    parent: Option<String>,
    /// Of the log row of that send.
    send_id: String,
    /// Names of the secrets the hooks have read: this request carries them, whatever they look like in it.
    pub carried: Vec<String>,
    /// Everything hidden in the other send.
    mask: SecretSet,
    /// Variables the hooks wrote.
    written: BTreeMap<String, String>,
    /// For this send only.
    vars: Vec<EnvVar>,
    /// Why this request is not sent at all.
    pub refusal: Option<&'static str>,
    back: Mutex<Back>,
}

/// What it gives back besides the outcome.
#[derive(Default)]
struct Back {
    carried: BTreeSet<String>,
    without_hooks: bool,
    row: Option<LogRecord>,
}

impl FromHook {
    pub fn sent_by(&self) -> String {
        format!("{} of {}", self.hook, self.parent.as_deref().unwrap_or("a request that is not saved"))
    }

    fn edit(&self, change: impl FnOnce(&mut Back)) {
        change(&mut self.back.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Before anything looks at the request.
    pub fn prepare(&self, target: &mut Target, scope: &mut Environment) {
        target.mask.merge(self.mask.clone());
        for (name, value) in &self.written {
            target.environment.iter_mut().chain([&mut *scope]).for_each(|environment| put_secret(environment, name, value));
        }
        for var in &self.vars {
            scope.variables.retain(|known| known.key.trim() != var.key);
            scope.variables.push(var.clone());
            if var.secret {
                // In this request and its answer only.
                target.mask.add(&var.key, &var.value);
            }
        }
    }

    pub fn note_without_hooks(&self) {
        self.edit(|back| back.without_hooks = true);
    }

    pub fn note_carried(&self, names: &[String]) {
        self.edit(|back| back.carried.extend(names.iter().cloned()));
    }

    /// The row waits until the other send is over: what its hooks do next may show that something in it is a secret.
    pub fn take_row(&self, row: LogRecord) {
        self.edit(|back| back.row = Some(LogRecord { parent_send_id: Some(self.send_id.clone()), sent_by_hook: Some(self.sent_by()), ..row }));
    }
}

/// The requests the hooks of one send have sent.
#[derive(Default)]
pub(crate) struct SentByHooks {
    /// What their rows and that of the send have in common; `None` = there are none.
    pub send_id: Option<String>,
    pub rows: Vec<LogRecord>,
}

impl GatewayHost<'_> {
    pub(crate) fn send_request(&mut self, path: &str, vars: &[(String, String)], reads: &HookReads) -> HookReply<HookResponse> {
        self.trail.budget.take_send().map_err(HookRefusal::Stop)?;
        // Each is hidden in many spellings.
        if vars.iter().any(|(_, value)| value.len() > MAX_SENT_VALUE) {
            return Err(format!("a value for `send` cannot be longer than {} KB", MAX_SENT_VALUE >> 10).into());
        }
        let texts: Vec<String> = vars.iter().flat_map(|(name, value)| [name.clone(), value.clone()]).collect();
        self.refuse_guess(&texts, reads)?;
        let Some(collection) = self.record.collection.clone() else { return Err("send works only in a collection".to_string().into()) };
        let shown_to_agents = self.caller.is_agent() && self.target.hooks.before.iter().chain(&self.target.hooks.after).any(|hook| hook.show_to_agents);
        if shown_to_agents {
            self.trail.exchanged.note_sent(vars);
        }
        let Chosen { path: found, doc, inherited, refusal } = self.choose(&collection, path)?;
        let from = Arc::new(FromHook { refusal, ..self.from_hook(vars, reads)? });
        let ctx = SendContext {
            from_hook: Some(from.clone()),
            sent: None,
            stream: None,
            upgrade: None,
            also_fetch: Vec::new(),
            inherited,
            unconfirmed_captures: None,
            unconfirmed_hooks: None,
            ..self.ctx.clone()
        };
        let outcome = dispatch(&ctx, &doc, Some(&collection), Some(&found), self.record.environment.as_deref(), self.caller, None);
        let back = std::mem::take(&mut *from.back.lock().unwrap_or_else(PoisonError::into_inner));
        self.target.sent_by_hooks.rows.extend(back.row);
        let name = found.as_str().split_once('/').map_or(found.as_str(), |(_, name)| name);
        if back.without_hooks {
            self.trail.now.remarks.push(format!("{name} was sent without its own hooks"));
        }
        self.note_left_out(name, outcome.record());
        self.trail.answers.extend(back.carried);
        let answer = self.take_in(&collection, outcome);
        if let Some(answer) = answer.as_ref().ok().filter(|_| shown_to_agents) {
            self.trail.exchanged.note_received(answer);
        }
        answer
    }

    /// The script may catch the error, and then nothing else would say that this did not happen.
    fn note_left_out(&mut self, name: &str, record: &MaskedSendRecord) {
        if matches!(record.outcome, SendResult::Denied | SendResult::Blocked) {
            self.trail.now.leave_out(format!("{name} was not sent: {}", record.error.as_deref().unwrap_or_default()));
        }
        for capture in &record.captures {
            let failed = capture.error.as_ref().map(|error| format!("capture into {}: {error}", capture.into));
            if let Some(why) = failed.as_ref().or(capture.warning.as_ref()) {
                self.trail.now.leave_out(format!("{name}: {why}"));
            }
        }
    }

    fn from_hook(&mut self, vars: &[(String, String)], reads: &HookReads) -> HookReply<FromHook> {
        for (name, _) in vars {
            ensure_variable_name(name).and_then(|()| ensure_own_name(name)).map_err(|error| format!("{error:#}"))?;
        }
        // Later answers may repeat a signature as well.
        let place = Place { ws: &self.ctx.workspace, collection: self.record.collection.as_deref(), keeper: Keeper::Hook };
        place.keep_signatures(reads.derived.iter()).map_err(|error| format!("{error:#}"))?;
        let mut mask = self.target.mask.clone();
        mask.merge(self.trail.answer_secrets.clone());
        let reads = self.trail.reads_with(reads);
        let carried = secrets_read(&reads, &self.trail.answers, self.scope);
        let secret = !carried.is_empty();
        let send_id = match &self.target.sent_by_hooks.send_id {
            Some(id) => id.clone(),
            None => new_send_id().map_err(|error| format!("{error:#}"))?,
        };
        self.target.sent_by_hooks.send_id = Some(send_id.clone());
        Ok(FromHook {
            hook: self.hook.place.to_string(),
            parent: self.record.item_path.clone(),
            send_id,
            carried,
            mask,
            written: self.trail.written.clone(),
            vars: vars.iter().map(|(name, value)| EnvVar { secret, ..EnvVar::new(name, value) }).collect(),
            refusal: None,
            back: Mutex::default(),
        })
    }

    /// What the answer brought is hidden in the send the hook belongs to before the script gets any of it.
    fn take_in(&mut self, collection: &str, outcome: SendOutcome) -> HookReply<HookResponse> {
        let store = TrustedCollection::open(&self.ctx.workspace, collection).map_err(|error| format!("{error:#}"))?;
        store.add_all_secrets(&mut self.target.mask);
        mask_kept(&self.ctx.workspace, &mut self.target.mask);
        self.see_captured(collection, outcome.record());
        match outcome {
            SendOutcome::Sent { mut response, record } => {
                if record.response_body.as_deref() == Some(RESPONSE_WITHHELD) {
                    return Err(RESPONSE_WITHHELD.to_string().into());
                }
                self.trail.note_answer(&response);
                self.trail.answers.extend(names_in(&response, &self.target.mask));
                Ok(answer_for_script(&mut response, [&self.target.mask]))
            }
            outcome if outcome.record().outcome == SendResult::Cancelled => Err(HookRefusal::Stop(HookError::Cancelled)),
            // The text for everybody, not the one for the user's own screen.
            outcome => Err(outcome.record().error.clone().unwrap_or_else(|| "the request was not sent".into()).into()),
        }
    }

    /// The captures of that request that were stored: `vars.get` and a second try use the new values.
    fn see_captured(&mut self, collection: &str, record: &MaskedSendRecord) {
        let kept = record.captures.iter().filter(|capture| capture.error.is_none() && capture.warning.is_none() && !capture.needs_confirmation);
        let (for_run, stored): (Vec<_>, Vec<_>) = kept.partition(|capture| capture.scope == CaptureScope::Run);
        let mut values = self.ctx.run.as_ref().map(|run| run.variables()).unwrap_or_default();
        values.retain(|name, _| for_run.iter().any(|capture| capture.into == *name));
        if let Some(environment) = self.record.environment.as_deref().filter(|_| !stored.is_empty()) {
            let now = CollectionEnvironments::open(&self.ctx.workspace, collection).and_then(|all| all.load(environment));
            let rows = now.map(|now| now.variables).unwrap_or_default().into_iter();
            values.extend(rows.map(|var| (var.key.trim().to_string(), var.value)).filter(|(name, _)| stored.iter().any(|capture| capture.into == *name)));
        }
        // A folder variable hides one of the environment here as well.
        values.retain(|name, _| !self.target.inherited.variables.iter().any(|var| var.value.key.trim() == name));
        let is_visible = |name: &String| record.captures.iter().any(|capture| capture.into == *name && capture.note.is_some());
        values.iter().for_each(|(name, value)| if is_visible(name) { self.see_visible(name, value) } else { self.see(name, value) });
    }
}

fn names_in(response: &ResponseData, known: &SecretSet) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = response.headers.iter().flat_map(|(_, value)| known.names_in(value)).collect();
    names.extend(response.all_readings().iter().flat_map(|body| known.names_in(body)));
    names
}
