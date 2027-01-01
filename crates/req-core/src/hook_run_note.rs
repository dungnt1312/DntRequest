//! What a send remembers of its hooks: raw while it runs, and masked once at the end, when everything that must stay
//! hidden is known.

use crate::captured_values::Place;
use crate::hook_engine_report::DERIVED;
use crate::hook_engine_types::{HookBody, HookOutcome, HookReads, HookRequest};
use crate::hook_chain::{HookChain, PlannedHook};
use crate::hook_output_for_agents::{AgentHookNote, OutputForAgents};
use crate::hook_send_budget::SendBudget;
use crate::hook_switched_output::{ExchangedValues, OutputCleaner};
use crate::http_request_sender::ResponseData;
use crate::request_captures::{CaptureResult, CaptureScope};
use crate::response_credential_headers::redact_credentials;
use crate::secret_mask::SecretSet;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const NO_REQUEST: &str = "(no request of this collection)";
const WITHHELD: &str = "(not shown: the answer of this request is withheld)";

/// One hook of a send, masked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HookRunNote {
    /// `collection before`.
    pub name: String,
    pub time_ms: u64,
    /// With line breaks.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub console: String,
    /// What it changed in the request, by name: `header X-Signature`, `body`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    /// Variables it wrote.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub set: Vec<String>,
    /// Variables it wants to write, which wait for the user (`hook_write_approvals`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    /// Variables whose command it ran again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refreshed: Vec<String>,
    /// Requests it sent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<String>,
    /// What the user has to know about these: `auth/login was sent without its own hooks`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remarks: Vec<String>,
    /// Those of `remarks` that say what was not sent or not kept, although the script wanted it. A run is no success then.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `Hook failed: collection after: Line 3: ...`, of the first that failed.
pub(crate) fn failure_of(hooks: &[HookRunNote]) -> Option<String> {
    hooks.iter().find_map(|hook| Some(format!("Hook failed: {}: {}", hook.name, hook.error.as_ref()?)))
}

/// `request before: auth/login was not sent: ...`, all of them. No agent is told: what a script does may depend on a secret.
pub(crate) fn left_out_by(hooks: &[HookRunNote]) -> Vec<String> {
    hooks.iter().flat_map(|hook| hook.left_out.iter().map(move |what| format!("{}: {what}", hook.name))).collect()
}

/// What the gateway did for one hook, besides what `HookOutcome` says.
#[derive(Default)]
pub(crate) struct HookDeeds {
    pub waiting: Vec<String>,
    pub refreshed: Vec<String>,
    /// Paths it wanted to send that are no request. They are not shown: the text may come from anywhere, and a mask in it
    /// would tell what it is.
    pub unknown: Vec<String>,
    pub remarks: Vec<String>,
    /// Why it could not write a variable. The script got the error, so this is only worth a word when it caught that.
    pub refused_writes: Vec<String>,
    /// See `HookRunNote`.
    left_out: Vec<String>,
}

impl HookDeeds {
    pub fn leave_out(&mut self, what: String) {
        if !self.left_out.contains(&what) {
            self.left_out.push(what);
        }
    }
}

struct Run {
    name: String,
    changes: Vec<String>,
    outcome: HookOutcome,
    deeds: HookDeeds,
}

/// The hooks of one send that ran so far. Holds real values, so it has no `Debug`.
#[derive(Default)]
pub(crate) struct HookTrail {
    runs: Vec<Run>,
    /// Of the hook that is running.
    pub now: HookDeeds,
    pub budget: SendBudget,
    /// Secret variables the hooks wrote, stored or not, and those a request they sent has captured: what comes later in this
    /// send sees them.
    pub written: BTreeMap<String, String>,
    /// Secrets the requests the hooks sent went out with or came back with. They count as read, but explain no guess.
    pub answers: BTreeSet<String>,
    /// Command secrets whose command failed in this send, with the error. `vars.get` does not start it again.
    pub failed_commands: BTreeMap<String, String>,
    /// Every variable a hook of this send got a value of, also before a refresh.
    pub read: BTreeSet<String>,
    /// See `HookOutcome::secrets`.
    pub secrets: BTreeSet<String>,
    /// Credentials the server made up; the record of the answer hides them too.
    pub answer_secrets: SecretSet,
    /// Filled for agents only.
    pub agents: OutputForAgents,
    /// The same.
    pub exchanged: ExchangedValues,
}

impl HookTrail {
    /// `before` = the request this hook was given.
    pub fn add(&mut self, name: String, before: &HookRequest, outcome: HookOutcome) {
        self.read.extend(outcome.read.iter().cloned());
        self.secrets.extend(outcome.secrets.iter().cloned());
        let refused = std::mem::take(&mut self.now.refused_writes);
        if outcome.error.is_none() {
            refused.into_iter().for_each(|why| self.now.leave_out(why));
        }
        self.runs.push(Run { name, changes: changes(before, &outcome.request), outcome, deeds: std::mem::take(&mut self.now) });
    }

    /// What an agent may read of the hook that just ran, before `add` takes it.
    pub fn note_for_agents(&mut self, hook: &PlannedHook, after: bool, before: &HookRequest, outcome: &HookOutcome, got_at_a_secret: bool) {
        self.agents.note(hook, after, &changes(before, &outcome.request), outcome, &self.now, got_at_a_secret);
    }

    /// `known` = everything that is secret in this send or workspace.
    fn cleaner(&mut self, mut known: SecretSet) -> OutputCleaner {
        if self.exchanged.too_many {
            self.agents.drop_switched();
        }
        known.merge(self.answer_secrets.clone());
        OutputCleaner::new(known, &self.exchanged)
    }

    /// What the agent reads of the hooks `chain` of this send.
    pub fn view_for_agents(&mut self, chain: &HookChain, known: SecretSet) -> Vec<AgentHookNote> {
        let cleaner = self.cleaner(known.clone());
        self.agents.view(chain, &known, &cleaner)
    }

    /// See `OutputForAgents::failure`.
    pub fn failure_for_agents(&mut self, so: &str, known: SecretSet) -> String {
        let cleaner = self.cleaner(known.clone());
        self.agents.failure(so, &known, &cleaner)
    }

    /// The request is made again from its start. What a hook sent or wrote has happened and stays.
    pub fn restart(&mut self) {
        self.agents.restart();
        self.runs.retain(|run| !run.outcome.sent.is_empty() || !run.outcome.set.is_empty());
    }

    /// With those of the hook that is running.
    pub fn reads_with(&self, now: &HookReads) -> HookReads {
        let mut reads = self.reads();
        reads.read.extend(now.read.iter().cloned());
        reads.secrets.extend(now.secrets.iter().cloned());
        reads.derived.extend(now.derived.iter().cloned());
        reads
    }

    pub fn reads(&self) -> HookReads {
        HookReads { read: self.read.clone(), secrets: self.secrets.clone(), derived: self.derived().cloned().collect() }
    }

    /// The signatures and hashes the hooks made.
    fn derived(&self) -> impl Iterator<Item = &String> + Clone {
        self.runs.iter().flat_map(|run| &run.outcome.derived)
    }

    /// Hides what the hooks made in `mask`, and in later answers too: a server may repeat a signature later. After an
    /// error nothing of it may be sent.
    pub fn hide_derived(&self, mask: &mut SecretSet, place: Place) -> anyhow::Result<()> {
        mask.add_hex_copies();
        mask.add_all(self.derived().map(|value| (DERIVED, value.as_str())));
        place.keep_signatures(self.derived())
    }

    /// The writes that wait for the user, each once. A run and a check tell of them as of a capture that waits.
    pub fn waiting_writes(&self, known: &SecretSet) -> Vec<CaptureResult> {
        let mut found: Vec<CaptureResult> = Vec::new();
        for (run, name) in self.runs.iter().flat_map(|run| run.deeds.waiting.iter().map(move |name| (run, name))) {
            let into = known.mask(name);
            if !found.iter().any(|known| known.into == into) {
                let warning = format!("\"{into}\" was not kept: the user has not confirmed yet that the hook {} writes it (Approvals)", known.mask(&run.name));
                found.push(CaptureResult { into, scope: CaptureScope::Environment, error: None, warning: Some(warning), note: None, needs_confirmation: true, by_hook: true });
            }
        }
        found
    }

    pub fn note_answer(&mut self, response: &ResponseData) {
        let shown = redact_credentials(&response.headers);
        let hidden = response.headers.iter().zip(&shown).filter(|(real, shown)| real.1 != shown.1);
        // `Bearer abc`: also what follows the scheme.
        let parts = hidden.flat_map(|((name, value), _)| [value.as_str(), value.rsplit(' ').next().unwrap_or_default()].map(|part| (name.as_str(), part)));
        self.answer_secrets.add_all(parts);
    }

    /// `known` = everything that is secret in this send. `withheld`: nobody may see the answer, so nothing of what a
    /// hook said about it either.
    pub fn notes(&self, known: &SecretSet, withheld: bool) -> Vec<HookRunNote> {
        if self.runs.is_empty() {
            return Vec::new();
        }
        let mut known = known.clone();
        known.merge(self.answer_secrets.clone());
        let note = |run: &Run| {
            let (name, time_ms) = (known.mask(&run.name), run.outcome.time_ms);
            let masked = |texts: &[String]| -> Vec<String> { texts.iter().map(|text| known.mask(text)).collect() };
            let left_out = masked(&run.deeds.left_out);
            if withheld {
                return HookRunNote { name, time_ms, error: run.outcome.error.is_some().then(|| WITHHELD.to_string()), console: if run.outcome.console.is_empty() { String::new() } else { WITHHELD.to_string() }, left_out, ..Default::default() };
            }
            let report = run.outcome.report(&known);
            let console = if report.console_cut { format!("{}\n(more was printed than is kept)", report.console) } else { report.console };
            let deeds = &run.deeds;
            let waiting = masked(&deeds.waiting);
            let set = report.set.into_iter().filter(|name| !waiting.contains(name)).collect();
            let sent = run.outcome.sent.iter().zip(report.sent).map(|(path, shown)| if deeds.unknown.contains(path) { NO_REQUEST.to_string() } else { shown }).collect();
            HookRunNote { name, time_ms, console, changes: masked(&run.changes), set, waiting, refreshed: masked(&deeds.refreshed), sent, remarks: [masked(&deeds.remarks), left_out.clone()].concat(), left_out, error: report.error }
        };
        self.runs.iter().map(note).collect()
    }
}

/// Name and value of each `name=value`, as written.
pub(crate) fn query_pairs(url: &str) -> Vec<&str> {
    let query = url.split('#').next().unwrap_or_default().split_once('?').map_or("", |(_, query)| query);
    query.split('&').filter(|pair| !pair.is_empty()).collect()
}

pub(crate) fn pair_name(pair: &str) -> &str {
    pair.split('=').next().unwrap_or_default()
}

/// By name, never with a value.
fn changes(before: &HookRequest, after: &HookRequest) -> Vec<String> {
    let mut found = Vec::new();
    if before.method != after.method {
        found.push("method".to_string());
    }
    let address = |url: &str| Url::parse(url).map(|url| format!("{}{}", url.origin().ascii_serialization(), url.path())).unwrap_or_default();
    if address(&before.url) != address(&after.url) {
        found.push("URL".to_string());
    }
    let mut note = |what: &str, name: &str, removed: bool| {
        let text = format!("{what} {name}{}", if removed { " removed" } else { "" });
        if !found.contains(&text) {
            found.push(text);
        }
    };
    let (old, new) = (query_pairs(&before.url), query_pairs(&after.url));
    new.iter().filter(|pair| !old.contains(pair)).for_each(|pair| note("query", pair_name(pair), false));
    old.iter().filter(|pair| !new.iter().any(|now| pair_name(now) == pair_name(pair))).for_each(|pair| note("query", pair_name(pair), true));
    after.headers.iter().filter(|row| !before.headers.contains(row)).for_each(|(name, _)| note("header", name, false));
    before.headers.iter().filter(|(name, _)| !after.headers.iter().any(|(now, _)| now.eq_ignore_ascii_case(name))).for_each(|(name, _)| note("header", name, true));
    let text = |body: &HookBody| if let HookBody::Text(text) = body { text.clone() } else { String::new() };
    if text(&before.body) != text(&after.body) {
        found.push("body".to_string());
    }
    found
}