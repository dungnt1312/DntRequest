//! Command secrets in a send. Until the send is allowed a stand-in takes the place of each value, so that the question
//! and the egress guard know the variable while nothing has run. `fetch_commands` comes after the yes and puts the
//! values in; `give_up_refused` drops those the server did not take, for `fetch_commands` to get others.

use crate::captured_values::{Keeper, Place};
use crate::command_secret::{CommandError, CommandFailure, CommandSecret};
use crate::command_secret_cache::{CommandKey, fetch, forget_stale, kept_value};
use crate::egress_guard::secret_in;
use crate::environment_store::{EnvVar, Environment, VariableSource};
use crate::http_request_resolve::wire_origin;
use crate::http_request_sender::ResolvedRequest;
use crate::http_transfer::CANCELLED;
use crate::request_model::RequestDoc;
use crate::request_settings::ProxySetting;
use crate::secret_mask::SecretSet;
use crate::send_gateway_parts::Stop;
use crate::send_gateway_types::SendContext;
use crate::send_record_request::{secrets_in, templates};
use crate::send_target::Target;
use crate::trusted_collection_store::TrustedCollection;
use anyhow::{Result, anyhow};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

static SEED: LazyLock<Option<[u8; 16]>> = LazyLock::new(|| {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).ok().map(|()| bytes)
});

/// What stands for the value of `name` while it is not known: random for each start of the app, never shown and never
/// sent.
pub(crate) fn stand_in(name: &str) -> Result<String> {
    let seed = SEED.as_ref().ok_or_else(|| anyhow!("cannot make a random value"))?;
    let hash = Sha256::new().chain_update(seed).chain_update(name.as_bytes()).finalize();
    Ok(hash.iter().take(16).map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) fn is_from_command(var: &EnvVar) -> bool {
    var.source == VariableSource::Command
}

/// One variable of the environment that gets its value from a command.
struct CommandVariable {
    key: CommandKey,
    /// `None` = not set on this computer.
    command: Option<CommandSecret>,
    /// The value this send uses, once it is known.
    value: Option<String>,
    /// It was there before this send.
    kept: bool,
}

/// Those of the environment of one send. Holds values, so it has no `Debug`.
#[derive(Default)]
pub(crate) struct CommandVariables {
    collection: String,
    all: Vec<CommandVariable>,
}

fn put(environment: &mut Environment, name: &str, value: &str) {
    for var in environment.variables.iter_mut().filter(|v| is_from_command(v) && v.enabled && v.key.trim() == name) {
        var.value = value.to_string();
    }
}

impl CommandVariables {
    /// Puts the kept value or a stand-in into each command variable of `environment`.
    pub fn fill(collection: &str, name: &str, environment: &mut Environment, trusted: &TrustedCollection) -> Result<Self> {
        let mut all: Vec<CommandVariable> = Vec::new();
        for var in environment.variables.iter_mut().filter(|v| is_from_command(v) && v.enabled && !v.key.trim().is_empty()) {
            let key = trusted.command_key(name, &var.key);
            let command = trusted.command(name, &var.key);
            let value = command.as_ref().and_then(|command| kept_value(&key, command));
            var.value = match &value {
                Some(value) => value.clone(),
                None => stand_in(&key.name)?,
            };
            all.push(CommandVariable { key, command, value, kept: true });
        }
        Ok(Self { collection: collection.to_string(), all })
    }

    /// Whether `name` is a command variable without a command on this computer.
    pub fn is_missing(&self, name: &str) -> bool {
        self.all.iter().any(|variable| variable.key.name == name && variable.command.is_none())
    }

    pub fn names(&self) -> Vec<String> {
        self.all.iter().map(|variable| variable.key.name.clone()).collect()
    }

    /// The server answered `status`: drops the kept values among `names` that this makes stale. Returns the names that
    /// may get another one now (`forget_stale`).
    pub fn give_up_refused(&self, names: &[String], status: Option<u16>) -> Vec<String> {
        let stale = |variable: &&CommandVariable| variable.kept && variable.command.as_ref().is_some_and(|command| status.is_some_and(|status| command.refresh_on.contains(&status)));
        let known = self.all.iter().filter(stale).filter_map(|variable| Some((&variable.key, variable.value.as_ref()?)));
        known.filter(|(key, value)| names.contains(&key.name) && forget_stale(key, value)).map(|(key, _)| key.name.clone()).collect()
    }

    /// A hook wants another value of `name`. `false` = not so soon after the last one (`forget_stale`).
    pub fn give_up(&self, name: &str) -> bool {
        let known = self.all.iter().find(|variable| variable.key.name == name).and_then(|variable| Some((&variable.key, variable.value.as_ref()?)));
        known.is_none_or(|(key, value)| forget_stale(key, value))
    }

    /// Gets the value of `name` and says whether it is another one than this send has so far.
    fn get(&mut self, ctx: &SendContext, name: &str, by_user: bool) -> Result<Option<String>, CommandFailure> {
        let Some(variable) = self.all.iter_mut().find(|variable| variable.key.name == name) else { return Err(CommandError::NotSet.into()) };
        let command = variable.command.as_ref().ok_or(CommandError::NotSet)?;
        let (ws, collection, environment, hidden_as) = (ctx.workspace.clone(), self.collection.clone(), variable.key.environment.clone(), name.to_string());
        let keep = move |value: &str| {
            Place { ws: &ws, collection: Some(&collection), keeper: Keeper::Command }.keep_value(&hidden_as, value);
            let kept = TrustedCollection::open(&ws, &collection).and_then(|trusted| trusted.remember_command_value(&environment, &hidden_as, value));
            kept.map_err(|_| CommandError::NotKept)
        };
        let fetched = fetch(&variable.key, command, &ctx.workspace, ctx.cancel.as_deref(), by_user, keep)?;
        let changed = variable.value.as_ref() != Some(&fetched.value);
        variable.kept = fetched.from_cache;
        variable.value = Some(fetched.value.clone());
        Ok(changed.then_some(fetched.value))
    }

    /// Whether the value of `name` is not known yet.
    pub fn is_open(&self, name: &str) -> bool {
        self.all.iter().any(|variable| variable.key.name == name && variable.value.is_none())
    }

    fn stand_ins(&self) -> SecretSet {
        let mut open = SecretSet::default();
        for variable in self.all.iter().filter(|variable| variable.value.is_none()) {
            stand_in(&variable.key.name).iter().for_each(|value| open.add(&variable.key.name, value));
        }
        open
    }

    /// The name of one whose value is not known although `request` needs it.
    pub fn stand_in_of(&self, request: &ResolvedRequest) -> Option<String> {
        secret_in(request, &self.stand_ins()).map(String::from)
    }

    /// Whether the body of `request` will be another one once the commands have run.
    pub fn body_is_open(&self, request: &ResolvedRequest) -> bool {
        request.body.as_ref().is_some_and(|body| body.find_secret(&self.stand_ins()).is_some())
    }
}

/// The command variables that `doc` refers to: in what is sent and in what its answer is compared with.
pub(crate) fn commands_of(doc: &RequestDoc, scope: &Environment) -> Vec<String> {
    let expected = doc.assertions.iter().filter(|a| a.enabled).map(|a| a.expected.as_str());
    let texts: Vec<&str> = templates(doc).into_iter().chain(expected).collect();
    commands_in(&texts, scope)
}

pub(crate) fn commands_in(texts: &[&str], scope: &Environment) -> Vec<String> {
    let is_command = |name: &String| scope.variables.iter().any(|v| is_from_command(v) && v.enabled && v.key.trim() == name);
    secrets_in(texts, scope).into_iter().filter(is_command).collect()
}

/// Where a request goes is asked about before the command has run, so its output cannot be part of that.
pub(crate) fn ensure_not_in_address(doc: &RequestDoc, scope: &Environment, names: &[String]) -> Result<(), Stop> {
    let proxy = if let ProxySetting::Url { url } = &doc.settings.proxy { url.as_str() } else { "" };
    for name in names {
        let with = |probe: &str| {
            let mut vars = scope.vars();
            vars.insert(name.clone(), probe.to_string());
            [doc.url.as_str(), proxy].map(|text| wire_origin(text, &vars))
        };
        // Both are valid as a host, a part of one and a port.
        if with("1") != with("2") {
            return Err(Stop::Failed(format!("\"{name}\" gets its value from a command, so it cannot be the host or the proxy of a request")));
        }
    }
    Ok(())
}

/// Runs what `names` need, after the user or the policy has let the send go, and puts the values where the request takes
/// them from. Returns those that are new to this send, as (name, value).
pub(crate) fn fetch_commands(ctx: &SendContext, target: &mut Target, scope: &mut Environment, names: &[String], by_user: bool) -> Result<Vec<(String, String)>, Stop> {
    let mut new = Vec::new();
    for name in names {
        let value = target.commands.get(ctx, name, by_user).map_err(|failure| match failure.error {
            CommandError::Cancelled => Stop::Cancelled(CANCELLED.to_string()),
            _ => Stop::NoValue { public: failure.public_text(name), for_user: target.mask.mask(&failure.text_for_user(name)), for_agent: None },
        })?;
        let Some(value) = value else { continue };
        target.mask.add(name, &value);
        target.environment.iter_mut().chain([&mut *scope]).for_each(|environment| put(environment, name, &value));
        new.push((name.clone(), value));
    }
    Ok(new)
}
