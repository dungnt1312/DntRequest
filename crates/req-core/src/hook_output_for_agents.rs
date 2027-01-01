//! What an agent may read of the hooks around its own send. Hiding values is not enough here: the agent shapes the request,
//! and a script that compares a secret with it could answer "yes" in any words, by a line more or less, a name or an error.
//! So the output is shown as far as no secret can have touched it. From the first hook on that got at one, an agent gets
//! the names of the hooks the send has, which it would get in every case, and nothing about what they did.
//!
//! The exception is the user's: for a hook with the switch "Show output to agents (secrets masked)" an agent gets what it
//! printed, its error and the names it wrote in any case, cleaned by `hook_switched_output`.

use crate::hook_chain::{HookChain, PlannedHook};
use crate::hook_engine_types::{HookOutcome, HookReads};
use crate::hook_run_note::HookDeeds;
use crate::hook_switched_output::OutputCleaner;
use crate::secret_mask::SecretSet;
use serde::Serialize;
use std::collections::BTreeMap;

/// Of the console text of one hook. The user's own view keeps all of it.
const MAX_CONSOLE_BYTES: usize = 4096;
const MAX_ERROR_BYTES: usize = 1024;
const WITHHELD: &str = "not shown: this hook, or one that ran before it, may have read a secret or sent a request. What it did, and whether it ran at all, only the user can see, in the app";
/// Instead of the name of the hook and what it said.
const FAILED: &str = "Only the user can see which one and why, in the app";

/// One hook of a send for an agent.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AgentHookNote {
    pub name: String,
    /// When this is there, nothing else is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withheld: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub console: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub set: Vec<String>,
    /// Variables it wants to write, which wait for the user.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One hook that ran, raw.
struct Shown {
    place: String,
    /// Of a hook with the switch: the script. `open` = no secret was in reach, so the rest is shown as well.
    switched: Option<String>,
    open: bool,
    after: bool,
    time_ms: u64,
    console: String,
    changes: Vec<String>,
    set: Vec<String>,
    waiting: Vec<String>,
    error: Option<String>,
}

impl Shown {
    /// One closed hook after the answer closes them all: it may have dropped the answer the others spoke of.
    fn is_open(&self, closed: bool) -> bool {
        self.open && !(closed && self.after)
    }
}

/// Those of the hooks of one send that an agent may read about. Holds real values, so it has no `Debug`.
#[derive(Default)]
pub(crate) struct OutputForAgents {
    shown: Vec<Shown>,
    /// A secret was in reach. Never taken back: what runs from now on may depend on it.
    closed: bool,
}

/// Whether a script that ran like this can know anything of a secret. `known` = all that is hidden; `reads` = of all hooks of the
/// send so far; `secrets` = `secrets_read` of them; `vars` = the variables it saw.
pub(crate) fn got_at_a_secret(script: &str, outcome: &HookOutcome, deeds: &HookDeeds, reads: &HookReads, secrets: &[String], vars: &BTreeMap<String, String>, known: &SecretSet) -> bool {
    let holds_one = |text: &str| known.mask(text) != text;
    // The answer to `send` is not masked for the script, and an agent never sees it.
    let has_acted = !outcome.sent.is_empty() || !deeds.refreshed.is_empty();
    // A visible variable may hold what is a secret somewhere else.
    has_acted || !secrets.is_empty() || holds_one(script) || reads.read.iter().filter_map(|name| vars.get(name.trim())).any(|value| holds_one(value))
}

impl OutputForAgents {
    pub fn note(&mut self, hook: &PlannedHook, after: bool, changes: &[String], outcome: &HookOutcome, deeds: &HookDeeds, got_at_a_secret: bool) {
        self.closed |= got_at_a_secret;
        let place = hook.place.to_string();
        // Twice would say that the request was tried again, which is not for the agent to know (see `close`).
        let is_again = self.closed && self.shown.iter().any(|shown| shown.after == after && shown.place == place);
        if !is_again && (!self.closed || hook.show_to_agents) {
            // Half a value at the cut is no value a mask finds. An open hook may be closed by a later one.
            let whole = if outcome.console_cut && (self.closed || hook.show_to_agents) { outcome.console.len().saturating_sub(1) } else { outcome.console.len() };
            let mut console = outcome.console[..whole].join("\n");
            if outcome.console_cut {
                console.push_str("\n(more was printed than is kept)");
            }
            let set = outcome.set.iter().filter(|name| !deeds.waiting.contains(name)).cloned().collect();
            let switched = hook.show_to_agents.then(|| hook.script.clone());
            self.shown.push(Shown { place, switched, open: !self.closed, after, time_ms: outcome.time_ms, console, changes: changes.to_vec(), set, waiting: deeds.waiting.clone(), error: outcome.error.as_ref().map(ToString::to_string) });
        }
    }

    /// Nothing more is shown, and nothing of the hooks after the answer: the answer has something in it that the agent does
    /// not get to see, or it is dropped for another one, which is not for the agent to know.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// The same, and nobody but the user gets to see the answer: not even the switch shows what a hook said about it.
    pub fn close_answer(&mut self) {
        self.close();
        self.shown.retain(|hook| !hook.after);
    }

    /// The hooks run from the start for a reason that is no secret.
    pub fn restart(&mut self) {
        self.shown.retain(|hook| self.closed && hook.switched.is_none());
    }

    /// Too much would have to be hidden in what the switch shows.
    pub fn drop_switched(&mut self) {
        let closed = self.closed;
        self.shown.retain(|hook| hook.switched.is_none() || hook.is_open(closed));
    }

    /// The output turned out to be a guess.
    pub fn hide_all(&mut self) {
        self.shown.clear();
        self.closed = true;
    }

    fn open(&self) -> impl Iterator<Item = &Shown> {
        self.shown.iter().filter(|hook| hook.switched.is_some() || hook.is_open(self.closed))
    }

    /// Everything the agent is about to read, as the scripts made it.
    pub fn texts(&self) -> Vec<String> {
        self.open().flat_map(|hook| [&hook.console].into_iter().chain(&hook.error).chain(&hook.changes).chain(&hook.set).chain(&hook.waiting)).cloned().collect()
    }

    fn view_of_switched(&self, hook: &Shown, script: &str, cleaner: &OutputCleaner) -> AgentHookNote {
        // Clean already: only the length is left.
        let capped = |text: String, limit: usize| SecretSet::default().mask_capped(&text, limit);
        AgentHookNote {
            name: hook.place.clone(),
            console: match capped(cleaner.clean(&hook.console), MAX_CONSOLE_BYTES) {
                (text, true) => format!("{text}\n(cut)"),
                (text, false) => text,
            },
            set: cleaner.clean_names(&hook.set, script),
            waiting: cleaner.clean_names(&hook.waiting, script),
            error: hook.error.as_ref().map(|error| capped(cleaner.clean(error), MAX_ERROR_BYTES).0),
            ..Default::default()
        }
    }

    /// `hooks` = all of the send. `known` hides what is left to hide, although nothing should be; `cleaner` what a hook with
    /// the switch may have printed.
    pub fn view(&self, hooks: &HookChain, known: &SecretSet, cleaner: &OutputCleaner) -> Vec<AgentHookNote> {
        let masked = |texts: &[String]| texts.iter().map(|text| known.mask(text)).collect();
        let open = |hook: &Shown| AgentHookNote {
            name: hook.place.clone(),
            withheld: None,
            time_ms: Some(hook.time_ms),
            console: match known.mask_capped(&hook.console, MAX_CONSOLE_BYTES) {
                (text, true) => format!("{text}\n(cut)"),
                (text, false) => text,
            },
            changes: masked(&hook.changes),
            set: masked(&hook.set),
            waiting: masked(&hook.waiting),
            error: hook.error.as_ref().map(|error| known.mask_capped(error, MAX_ERROR_BYTES).0),
        };
        let mut notes: Vec<AgentHookNote> = self.open().map(|hook| match &hook.switched {
            Some(script) if !hook.is_open(self.closed) => self.view_of_switched(hook, script, cleaner),
            _ => open(hook),
        }).collect();
        if self.closed {
            let names = hooks.before.iter().map(|hook| (false, hook)).chain(hooks.after.iter().map(|hook| (true, hook))).map(|(after, hook)| (after, hook.place.to_string()));
            let rest = names.filter(|(after, name)| !self.open().any(|shown| shown.after == *after && shown.place == *name));
            notes.extend(rest.map(|(_, name)| AgentHookNote { name, withheld: Some(WITHHELD), ..Default::default() }));
        }
        notes
    }

    /// Why nothing was sent, for the agent. `so` = `nothing was sent`.
    pub fn failure(&self, so: &str, known: &SecretSet, cleaner: &OutputCleaner) -> String {
        let last = self.shown.last().and_then(|hook| Some((hook, hook.error.as_ref()?)));
        let error = match last {
            Some((_, error)) if !self.closed => known.mask_capped(error, MAX_ERROR_BYTES).0,
            Some((hook, error)) if hook.switched.is_some() => SecretSet::default().mask_capped(&cleaner.clean(error), MAX_ERROR_BYTES).0,
            _ => return format!("{A_HOOK_FAILED}, so {so}. {FAILED}"),
        };
        format!("The hook \"{}\" failed, so {so}. {error}", last.map_or("", |(hook, _)| hook.place.as_str()))
    }
}

pub(crate) const A_HOOK_FAILED: &str = "A hook failed";

/// The error of a log row or a report for an agent. These are kept for the user, with the name of the hook.
pub(crate) fn error_for_agents(error: &str) -> String {
    match error.strip_prefix("The hook \"").and_then(|rest| rest.rsplit_once("\" failed, so ")) {
        Some((_, so)) => format!("{A_HOOK_FAILED}, so {so}. {FAILED}"),
        None => error.to_string(),
    }
}