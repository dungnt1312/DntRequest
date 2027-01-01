//! `vars.set`: a hook writes a variable of the environment its send uses, always as a secret. The value is hidden before
//! anything else happens to it, and it is stored only when the user has said yes to this write (`hook_write_approvals`).

use crate::agent_approval_defaults::ApprovalPlace;
use crate::approvals_inbox_records::{note_hook_write, note_hook_write_once};
use crate::caller_policy::Caller;
use crate::captured_values::{Keeper, Place, has_room};
use crate::collection_variable_write::ensure_protectable;
use crate::hook_engine_types::{HookReads, HookRefusal, HookReply};
use crate::hook_gateway_host::GatewayHost;
use crate::secret_variable_store::store_secret;
use crate::trusted_collection_store::TrustedCollection;
use crate::variable_substitution::{ensure_own_name, ensure_variable_name};
use anyhow::{Result, ensure};

/// As for a captured value.
const MAX_VALUE_BYTES: usize = 16 * 1024;

impl GatewayHost<'_> {
    pub(crate) fn write_variable(&mut self, name: &str, value: &str, reads: &HookReads) -> HookReply<()> {
        self.trail.budget.take_write().map_err(HookRefusal::Stop)?;
        // First, as everything after it takes longer with a long one.
        if value.len() > MAX_VALUE_BYTES {
            return Err(self.not_kept(format!("the value of a variable cannot be longer than {} KB", MAX_VALUE_BYTES >> 10)).into());
        }
        self.refuse_guess(&[name.to_string(), value.to_string()], reads)?;
        self.check(name, value, reads).map_err(|error| self.not_kept(format!("{error:#}")))?;
        self.target.mask.add(name, value);
        if !value.is_empty() {
            Place { ws: &self.ctx.workspace, collection: self.record.collection.as_deref(), keeper: Keeper::of(self.caller) }.keep_value(name, value);
        }
        self.keep(name, value).map_err(|error| self.not_kept(format!("{error:#}")))?;
        self.see(name, value);
        Ok(())
    }

    /// The error as the script gets it.
    fn not_kept(&mut self, error: String) -> String {
        let error = self.target.mask.mask(&error);
        self.trail.now.refused_writes.push(format!("a variable was not kept: {error}"));
        error
    }

    fn check(&self, name: &str, value: &str, reads: &HookReads) -> Result<()> {
        // Names are shown, logged and written into a file.
        let is_secret = self.target.mask.find(name).is_some() || self.trail.answer_secrets.find(name).is_some() || reads.derived.iter().any(|made| name.contains(made.as_str()));
        ensure!(!is_secret, "the name of a variable cannot hold a secret");
        ensure_variable_name(name)?;
        ensure_own_name(name)?;
        ensure_protectable(name, value)?;
        ensure!(!self.caller.is_agent() || has_room(&self.ctx.workspace), "too many values of agents have to be kept hidden, so \"{name}\" was not written");
        Ok(())
    }

    fn keep(&mut self, name: &str, value: &str) -> Result<()> {
        ensure!(!self.target.commands.names().iter().any(|own| own == name), "\"{name}\" gets its value from a command, so a hook cannot write it");
        let folder = self.target.inherited.variables.iter().find(|var| var.value.key.trim() == name);
        if let Some(folder) = folder {
            anyhow::bail!("\"{name}\" is a variable of the folder {}, so a hook cannot write it", folder.folder);
        }
        let (Some(collection), Some(environment)) = (&self.record.collection, &self.record.environment) else {
            anyhow::bail!("no environment is selected, so \"{name}\" cannot be written");
        };
        let (place, script, approvals) = (&self.hook.place, &self.hook.script, &self.target.hook_approvals);
        if self.is_typed_by_user() || approvals.may_write(place, script, environment, name) {
            let left_out = store_secret(self.ctx, self.caller, self.record, name, value)?;
            left_out.into_iter().for_each(|why| self.trail.now.leave_out(why));
            return Ok(());
        }
        if approvals.defaults.let_through(&ApprovalPlace::hook_write(place, environment, name)) {
            let left_out = store_secret(self.ctx, self.caller, self.record, name, value)?;
            // For the row in Approvals.
            note_hook_write_once(&self.ctx.workspace, approvals.write_to_note(collection, place, script, environment, name))?;
            left_out.into_iter().for_each(|why| self.trail.now.leave_out(why));
            return Ok(());
        }
        TrustedCollection::open(&self.ctx.workspace, collection)?.remember_waiting_value(name, value)?;
        note_hook_write(&self.ctx.workspace, approvals.write_to_note(collection, place, script, environment, name))?;
        if !self.trail.now.waiting.iter().any(|known| known == name) {
            self.trail.now.waiting.push(name.to_string());
        }
        Ok(())
    }

    /// The user's own tab has this very text, not saved yet.
    fn is_typed_by_user(&self) -> bool {
        let place = &self.hook.place;
        self.caller == Caller::User && place.is_request() && self.ctx.unconfirmed_hooks.as_ref().is_some_and(|waiting| !waiting.contains(&place.slot()))
    }
}
