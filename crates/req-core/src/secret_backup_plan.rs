//! What restoring one environment of a backup fills in and what it leaves alone. The preview shows this plan, and the
//! restore carries out the same one or nothing.

use crate::caller_policy::{Access, Caller, CallerPolicy};
use crate::command_secret_store::put_unconfirmed;
use crate::oauth2_settings::endpoint;
use crate::secret_backup::{Amounts, count};
use crate::secret_backup_contents::BackedUpEnvironment;
use crate::secret_vault::TrustedEnvironment;
use crate::shown_text::one_line;
use std::collections::BTreeSet;

/// Longer than any host name or variable, so that nothing that counts is cut.
const SHOWN_CHARS: usize = 300;

const CALLERS: [(Caller, &str); 4] = [(Caller::User, "You"), (Caller::Chat, "AI chat"), (Caller::Mcp, "MCP agents"), (Caller::Schedule, "Schedules")];

/// Names and counts only, never a value.
#[derive(Default, PartialEq)]
pub(crate) struct EnvironmentPlan {
    pub name: String,
    /// Secrets that are missing here.
    pub fills: Vec<String>,
    /// Variables that have a value or a command here.
    pub keeps: Vec<String>,
    /// Variable and program. The arguments may hold a password.
    pub commands: Vec<(String, String)>,
    /// Where the restored sign-in sends its client secret.
    pub sign_in: Option<Vec<String>>,
    pub keeps_sign_in: bool,
    pub becomes_production: bool,
    policy: PolicyPlan,
}

/// Choices of the backup about who can send.
#[derive(Default, PartialEq)]
struct PolicyPlan {
    taken: CallerPolicy,
    /// Those of them that allow more than an environment without a choice would.
    wider: CallerPolicy,
    not_taken: CallerPolicy,
}

fn choice(policy: &mut CallerPolicy, caller: Caller) -> &mut Option<Access> {
    match caller {
        Caller::User => &mut policy.user,
        Caller::Chat => &mut policy.chat,
        Caller::Mcp => &mut policy.mcp,
        Caller::Schedule => &mut policy.schedule,
    }
}

/// An environment that is known here never gets looser for anybody: "no choice" is one too, and a strict one in
/// production. A new one has nothing to loosen, but the user reads what the backup allows beyond the defaults.
fn policy_plan(backup: &BackedUpEnvironment, here: Option<&TrustedEnvironment>) -> PolicyPlan {
    let (mut from, own) = (backup.policy, here.map(|here| here.policy).unwrap_or_default());
    let production = backup.production || here.is_some_and(|here| here.production);
    let is_looser = |access: Access, than: Access| than.stricter(access) != access;
    let mut plan = PolicyPlan::default();
    for (caller, _) in CALLERS {
        let Some(access) = *choice(&mut from, caller) else { continue };
        let before = here.map(|here| here.policy.access(caller, here.production));
        if own != CallerPolicy::default() || before.is_some_and(|before| is_looser(access, before)) {
            if before != Some(access) {
                *choice(&mut plan.not_taken, caller) = Some(access);
            }
            continue;
        }
        *choice(&mut plan.taken, caller) = Some(access);
        if is_looser(access, CallerPolicy::default().access(caller, production)) {
            *choice(&mut plan.wider, caller) = Some(access);
        }
    }
    plan
}

/// `here`: what the vault has of an environment of that name. `has_value`: variables that have a value in the
/// environment file, where anybody can read it.
pub(crate) fn plan(backup: &BackedUpEnvironment, here: Option<&TrustedEnvironment>, has_value: &BTreeSet<String>) -> EnvironmentPlan {
    let policy = policy_plan(backup, here);
    let nothing = TrustedEnvironment::default();
    let here = here.unwrap_or(&nothing);
    let taken = |name: &String| has_value.contains(name.trim()) || here.commands.contains_key(name) || here.secrets.get(name).is_some_and(|value| !value.is_empty());
    let (keeps, fills): (Vec<String>, Vec<String>) = backup.secrets.keys().filter(|name| !backup.commands.contains_key(*name)).cloned().partition(taken);
    let (kept_commands, commands): (Vec<_>, Vec<_>) = backup.commands.iter().partition(|(name, _)| taken(name));
    EnvironmentPlan {
        name: backup.name.clone(),
        fills,
        keeps: keeps.into_iter().chain(kept_commands.into_iter().map(|(name, _)| name.clone())).collect(),
        commands: commands.into_iter().map(|(name, command)| (name.clone(), command.program.clone())).collect(),
        sign_in: (!backup.oauth.is_default() && here.oauth.is_default()).then(|| sign_in_hosts(backup)),
        keeps_sign_in: !backup.oauth.is_default() && !here.oauth.is_default(),
        becomes_production: backup.production && !here.production,
        policy,
    }
}

fn sign_in_hosts(backup: &BackedUpEnvironment) -> Vec<String> {
    let host = |address: &String| endpoint(address, "address").ok().and_then(|url| Some(url.host_str()?.to_string()));
    let hosts: BTreeSet<String> = [&backup.oauth.token_url, &backup.oauth.authorization_url].into_iter().filter_map(host).collect();
    hosts.into_iter().collect()
}

impl EnvironmentPlan {
    pub fn amounts(&self) -> Amounts {
        let settings = usize::from(self.becomes_production || self.policy.taken != CallerPolicy::default());
        Amounts { secrets: self.fills.len(), sign_ins: usize::from(self.sign_in.is_some()), commands: self.commands.len(), hosts: 0, settings }
    }

    pub fn kept(&self) -> usize {
        self.keeps.len() + usize::from(self.keeps_sign_in)
    }

    pub fn changes_nothing(&self) -> bool {
        self.amounts() == Amounts::default()
    }

    pub fn carry_out(&self, backup: &BackedUpEnvironment, here: &mut TrustedEnvironment) {
        for name in &self.fills {
            here.secrets.insert(name.clone(), backup.secrets[name].clone());
        }
        for (name, _) in &self.commands {
            put_unconfirmed(here, name, backup.commands[name].clone());
        }
        if self.sign_in.is_some() {
            here.oauth = backup.oauth.clone();
        }
        here.production |= backup.production;
        if self.policy.taken != CallerPolicy::default() {
            here.policy = self.policy.taken;
        }
    }

    /// For the user, before they say yes: what widens a right is always named.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.fills.is_empty() {
            lines.push(format!("{} to restore: {}", count(self.fills.len(), "secret"), names(&self.fills)));
        }
        if !self.keeps.is_empty() {
            lines.push(format!("Kept as they are: {}", names(&self.keeps)));
        }
        for (name, program) in &self.commands {
            lines.push(format!("Command of {}: {}. It does not run until you open it in the collection settings and save it", shown(name), shown(program)));
        }
        if let Some(hosts) = &self.sign_in {
            lines.push(if hosts.is_empty() { "OAuth 2 sign-in, without a complete address".into() } else { format!("OAuth 2 sign-in at {}", names(hosts)) });
        }
        if self.keeps_sign_in {
            lines.push("The OAuth 2 sign-in here is kept".into());
        }
        if self.becomes_production {
            lines.push("Becomes a production environment".into());
        }
        let policies = [("Who can send", self.policy.taken), ("This allows more than the defaults", self.policy.wider), ("Who can send is not taken over, what holds here stays", self.policy.not_taken)];
        lines.extend(policies.into_iter().filter(|(_, policy)| *policy != CallerPolicy::default()).map(|(what, policy)| format!("{what}: {}", policy_text(policy))));
        lines.into_iter().map(|line| format!("{}: {line}", shown(&self.name))).collect()
    }
}

fn policy_text(mut policy: CallerPolicy) -> String {
    let word = |access| match access {
        Access::Allow => "allow",
        Access::Ask => "ask",
        Access::Deny => "deny",
    };
    CALLERS.into_iter().filter_map(|(caller, who)| Some(format!("{who}: {}", word((*choice(&mut policy, caller))?)))).collect::<Vec<_>>().join(", ")
}

/// A file can hold any text, also one that is made to look like another line.
pub(crate) fn shown(text: &str) -> String {
    one_line(text, SHOWN_CHARS)
}

pub(crate) fn names(names: &[String]) -> String {
    names.iter().map(|name| shown(name)).collect::<Vec<_>>().join(", ")
}
