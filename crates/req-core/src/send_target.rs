//! What the gateway needs from a collection before sending: the environment with its secrets,
//! the trusted hosts, the log capture mode and everything to mask.

use crate::agent_approval_defaults::ApprovalDefaults;
use crate::send_gateway_commands::CommandVariables;
use crate::captured_values::{CapturedField, mask_kept};
use crate::cookie_jar_store::CookieJarStore;
use crate::dynamic_values::add_dynamic_values;
use crate::environment_store::{EnvVar, Environment};
use crate::folder_settings::Inherited;
use crate::hook_approvals::HookApprovals;
use crate::hook_chain::HookChain;
use crate::hook_inner_send::SentByHooks;
use crate::item_path::ItemPath;
use crate::oauth2_settings::ACCESS_TOKEN;
use crate::request_model::RequestDoc;
use crate::run_scope::RunScope;
use crate::secret_mask::SecretSet;
use crate::send_gateway::SendContext;
use crate::staged_environments::is_only_staged;
use crate::trusted_collection_store::{CaptureMode, TrustedCollection};
use anyhow::{Result, anyhow};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct Target {
    pub environment: Option<Environment>,
    pub allowed_hosts: Vec<String>,
    /// Those of them the user lets agents send secrets to without a certificate check.
    pub hosts_without_certificate_check: Vec<String>,
    pub capture: CaptureMode,
    pub mask: SecretSet,
    pub inherited: Inherited,
    /// The request as an agent's call wrote it out; `None` = the one that is saved (`guessed_secret`).
    pub inline: Option<RequestDoc>,
    /// `None` without a collection: nowhere to keep cookies.
    pub cookies: Option<CookieJarStore>,
    /// Response fields that hold secrets, known from earlier captures.
    pub captured_fields: Vec<CapturedField>,
    /// See `capture_approvals`.
    pub confirmed_captures: Vec<String>,
    /// What is applied without a yes. Nothing in a collection that is only staged.
    pub approval_defaults: ApprovalDefaults,
    /// The collection's own folder: the only one agents may take files from.
    pub folder: Option<PathBuf>,
    /// Variables of `environment` that get their value from a command.
    pub commands: CommandVariables,
    pub hook_approvals: HookApprovals,
    /// Read once by `send_gateway_hooks::plan_hooks`; a target that sends nothing has none.
    pub hooks: HookChain,
    pub sent_by_hooks: SentByHooks,
}

impl Target {
    /// The variables a send sees: environment, folders, then the run's own and the dynamic ones. The
    /// run's variables count as secrets of the environment.
    pub fn scope_for(&mut self, run: Option<&RunScope>) -> Result<Environment> {
        if let Some(run) = run.filter(|run| !run.variables().is_empty()) {
            run.add_to(self.environment.get_or_insert_default());
            run.variables().iter().filter(|(name, _)| !run.is_visible(name)).for_each(|(name, value)| self.mask.add(name, value));
        }
        let mut scope = self.inherited.scope(self.environment.as_ref());
        if let Some(run) = run {
            run.add_to(&mut scope);
        }
        add_dynamic_values(&mut scope)?;
        Ok(scope)
    }
}

/// `checked` with what may be newer: the policy, which the user may have tightened, and for a run the
/// secrets it has captured and the OAuth 2 token, which it may have renewed.
fn as_checked(checked: &Environment, trusted: &TrustedCollection, name: &str, run: Option<&RunScope>) -> Environment {
    let mut environment = checked.clone();
    (environment.production, environment.policy) = trusted.environment_policy(name);
    let Some(run) = run else { return environment };
    let captured = run.captured_names();
    for key in captured.iter().map(String::as_str).chain([ACCESS_TOKEN]) {
        let Some(value) = trusted.secret(name, key) else { continue };
        let mut known = false;
        for var in environment.variables.iter_mut().filter(|v| v.key.trim() == key) {
            (var.secret, var.value, known) = (true, value.clone(), true);
        }
        // A token nobody had when the run was checked is not part of it.
        if !known && captured.contains(key) {
            environment.variables.push(EnvVar::new(key, value));
        }
    }
    environment
}

/// What the folders of the request share with it. An inline request of a collection still gets what the collection does.
fn inherited_of(ctx: &SendContext, collection: &str, path: Option<&ItemPath>) -> Result<Inherited> {
    let folder = match path {
        Some(path) => path.parent(),
        None => Some(ItemPath::parse(collection)?),
    };
    match &ctx.inherited {
        Some(read) => Ok(read.clone()),
        None => Inherited::load(ctx.definitions.as_ref().unwrap_or(&ctx.workspace), folder.as_ref()),
    }
}

pub(crate) fn load_target(ctx: &SendContext, collection: Option<&str>, path: Option<&ItemPath>, environment: Option<&str>) -> Result<Target> {
    let Some(collection) = collection else {
        return match environment {
            Some(name) => Err(anyhow!("environment {name} needs a collection")),
            None => {
                let mut target = Target::default();
                mask_kept(&ctx.workspace, &mut target.mask);
                Ok(target)
            }
        };
    };
    if is_only_staged(&ctx.workspace, ctx.definitions.as_ref(), Some(collection)) {
        // It grants nothing: no allowed host, no approved hook or capture, no file, no cookies.
        let environment = environment.map(|name| ctx.staged.load_only_staged(&ctx.workspace, collection, name)).transpose()?;
        let mut mask = environment.as_ref().map(SecretSet::of).unwrap_or_default();
        ctx.staged.add_secrets(&mut mask);
        mask_kept(&ctx.workspace, &mut mask);
        return Ok(Target { inherited: inherited_of(ctx, collection, path)?, environment, mask, ..Default::default() });
    }
    let trusted = TrustedCollection::open(&ctx.workspace, collection)?;
    let is_new = environment.map_or(Ok(false), |name| ctx.staged.is_new(&ctx.workspace, collection, name))?;
    let mut read = match (environment, &ctx.checked_environment) {
        (Some(name), Some(checked)) => Some(as_checked(checked, &trusted, name, ctx.run.as_deref())),
        (Some(name), None) => Some(ctx.staged.load(&ctx.workspace, collection, name)?),
        (None, _) => None,
    };
    let commands = match (environment, &mut read) {
        (Some(name), Some(read)) => CommandVariables::fill(collection, name, read, &trusted)?,
        _ => CommandVariables::default(),
    };
    let environment = read;
    let mut mask = environment.as_ref().map(SecretSet::of).unwrap_or_default();
    trusted.add_all_secrets(&mut mask);
    ctx.staged.add_secrets(&mut mask);
    mask_kept(&ctx.workspace, &mut mask);
    let inherited = inherited_of(ctx, collection, path)?;
    let hook_approvals = HookApprovals::of(&trusted).for_staged(ctx.definitions.as_ref().map(|_| (&ctx.workspace, collection)));
    Ok(Target { inline: None, hook_approvals, approval_defaults: trusted.approval_defaults(), hooks: HookChain::default(), sent_by_hooks: SentByHooks::default(), commands, folder: Some(ctx.workspace.collection_dir(collection)?), captured_fields: trusted.captured_fields(), confirmed_captures: trusted.confirmed_captures().to_vec(), cookies: (!is_new).then(|| trusted.cookie_jar()), inherited, environment, allowed_hosts: trusted.allowed_hosts().to_vec(), hosts_without_certificate_check: trusted.hosts_without_certificate_check(), capture: trusted.capture_mode(), mask })
}
