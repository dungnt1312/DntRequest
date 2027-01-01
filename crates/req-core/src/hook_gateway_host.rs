//! What a hook script can ask of the send it belongs to. `vars.set` is in `hook_variable_writes`, `send` in
//! `hook_inner_send`. No lock is held while a script runs or here while something is asked, sent or started.

use crate::caller_policy::Caller;
use crate::environment_store::{EnvVar, Environment};
use crate::hook_chain::PlannedHook;
use crate::hook_engine_types::{HookError, HookHost, HookReads, HookRefusal, HookReply, HookResponse};
use crate::hook_run_note::HookTrail;
use crate::request_model::RequestDoc;
use crate::secret_guess_guard::{HitSecret, note_hit, refusal};
use crate::secret_mask::SecretSet;
use crate::send_gateway_commands::fetch_commands;
use crate::send_gateway_parts::Stop;
use crate::send_gateway_types::SendContext;
use crate::send_record::MaskedSendRecord;
use crate::send_target::Target;
use crate::wire_request_guesses::{HookSources, guess_handed_over};

pub(crate) struct GatewayHost<'a> {
    pub ctx: &'a SendContext,
    pub doc: &'a RequestDoc,
    pub target: &'a mut Target,
    pub scope: &'a mut Environment,
    pub caller: Caller,
    /// Of the send the hooks belong to: its collection, environment and request.
    pub record: &'a MaskedSendRecord,
    /// For agents, every secret of the workspace.
    pub known: Option<&'a SecretSet>,
    pub trail: &'a mut HookTrail,
    /// The one that is running.
    pub hook: PlannedHook,
    /// Values of commands that ran because a script asked for them, as (name, value).
    pub new: Vec<(String, String)>,
}

/// Every row of that name becomes this one.
pub(crate) fn put_secret(environment: &mut Environment, name: &str, value: &str) {
    environment.variables.retain(|var| var.key.trim() != name);
    environment.variables.push(EnvVar::new(name, value));
}

impl GatewayHost<'_> {
    /// `vars.get`, a second try and what the hooks send from now on see this value.
    pub fn see(&mut self, name: &str, value: &str) {
        self.trail.written.insert(name.to_string(), value.to_string());
        self.target.environment.iter_mut().chain([&mut *self.scope]).for_each(|environment| put_secret(environment, name, value));
    }

    /// `see` for a value that is no secret.
    pub fn see_visible(&mut self, name: &str, value: &str) {
        self.trail.written.remove(name);
        for environment in self.target.environment.iter_mut().chain([&mut *self.scope]) {
            environment.variables.retain(|var| var.key.trim() != name);
            environment.variables.push(EnvVar { secret: false, ..EnvVar::new(name, value) });
        }
    }

    /// An agent chose part of what the script works with. Put together to a secret it would come back as the name
    /// of that secret, so it ends the script and counts like a guess written into the request.
    pub fn refuse_guess(&self, texts: &[String], reads: &HookReads) -> Result<(), HookRefusal> {
        let Some(known) = self.known else { return Ok(()) };
        let mut known = known.clone();
        self.new.iter().for_each(|(name, value)| known.add(name, value));
        let named = || {
            let mut all = self.target.mask.clone();
            all.merge(known.clone());
            all
        };
        let scripts: Vec<String> = self.target.hooks.before.iter().chain(&self.target.hooks.after).map(|hook| hook.script.clone()).collect();
        let guess = guess_handed_over(self.doc, self.scope, &HookSources { reads: &self.trail.reads_with(reads), answers: &self.trail.answers, scripts: &scripts }, texts, &known, named);
        guess.map_or(Ok(()), |name| {
            let left = note_hit(&self.ctx.workspace, self.caller, HitSecret::of(&known, &name, None));
            Err(HookRefusal::Stop(HookError::Refused(refusal(left, None))))
        })
    }

    fn fetch(&mut self, name: &str) -> HookReply<()> {
        let new = fetch_commands(self.ctx, self.target, self.scope, &[name.to_string()], self.caller == Caller::User).map_err(|stop| match stop {
            Stop::Cancelled(_) => HookRefusal::Stop(HookError::Cancelled),
            // The error is the one for everybody: a script may print it.
            stop => {
                let why = stop.error().to_string();
                self.trail.failed_commands.insert(name.to_string(), why.clone());
                HookRefusal::Thrown(why)
            }
        })?;
        self.trail.failed_commands.remove(name);
        self.new.extend(new);
        Ok(())
    }
}

impl HookHost for GatewayHost<'_> {
    /// What the request itself would get for `{{name}}`.
    fn value(&mut self, name: &str) -> HookReply<Option<String>> {
        let name = name.trim();
        if self.target.commands.is_open(name) {
            // Until now it holds a stand-in.
            if let Some(why) = self.trail.failed_commands.get(name) {
                return Err(why.clone().into());
            }
            self.fetch(name)?;
        }
        Ok(self.scope.vars().get(name).cloned())
    }

    fn set_value(&mut self, name: &str, value: &str, reads: &HookReads) -> HookReply<()> {
        self.write_variable(name.trim(), value, reads)
    }

    fn refresh(&mut self, name: &str) -> HookReply<()> {
        let name = name.trim();
        self.trail.budget.take_refresh().map_err(HookRefusal::Stop)?;
        self.refuse_guess(&[name.to_string()], &HookReads::default())?;
        if !self.target.commands.names().iter().any(|own| own == name) {
            return Err(format!("`{name}` is not a command secret").into());
        }
        if !self.target.commands.give_up(name) {
            return Err(format!("`{name}` got a new value less than 30 seconds ago, so its command was not run again").into());
        }
        self.fetch(name)?;
        self.trail.now.refreshed.push(name.to_string());
        Ok(())
    }

    fn send(&mut self, path: &str, vars: &[(String, String)], reads: &HookReads) -> HookReply<HookResponse> {
        self.send_request(path, vars, reads)
    }
}
