//! What the sends of one collection run share: captured variables, the run's own cookies and the
//! user's one yes. Lives in memory only and has no `Debug`: it holds secret values.

use crate::app_paths::now_ms;
use crate::collection_run_plan::PlannedRequest;
use crate::cookie_jar_rules::{StoredCookie, accept};
use crate::environment_store::{EnvVar, Environment, VarMap};
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::send_gateway_types::SendQuestion;
use anyhow::{Result, anyhow};
use reqwest::Url;
use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One request as the user approved it with the whole run.
#[derive(Clone, Debug, PartialEq)]
struct ApprovedSend {
    item_path: Option<String>,
    method: String,
    destination: String,
    proxy: Option<String>,
    client_certificate: Option<String>,
    tls_unverified: bool,
    secrets: Vec<String>,
}

impl ApprovedSend {
    fn of(question: &SendQuestion) -> Self {
        let details = question.details.clone();
        Self {
            item_path: question.item_path.clone(),
            method: question.method.clone(),
            destination: details.destination,
            proxy: details.proxy,
            client_certificate: details.client_certificate,
            tls_unverified: details.tls_unverified,
            secrets: details.secrets,
        }
    }

    /// `captured` are secrets the run made itself; the plan could not name them.
    fn covers(&self, now: &Self, captured: &BTreeSet<String>) -> bool {
        let same = Self { secrets: Vec::new(), ..self.clone() } == Self { secrets: Vec::new(), ..now.clone() };
        same && now.secrets.iter().all(|name| self.secrets.contains(name) || captured.contains(name))
    }
}

pub struct RunScope {
    pub id: String,
    variables: Mutex<VarMap>,
    /// Those of `variables` that are no secrets.
    visible: Mutex<BTreeSet<String>>,
    /// `None` = the cookies of the environment are used and changed.
    cookies: Option<Mutex<Vec<StoredCookie>>>,
    /// Secrets of the environment this run made or was allowed to replace. A variable of the run that
    /// has the name of a secret does not count: it says nothing about that secret.
    stored: Mutex<BTreeSet<String>>,
    /// Secrets whose captured value is the one in the vault, written by this run or there already.
    captured: Mutex<BTreeSet<String>>,
    approved: Vec<ApprovedSend>,
    /// The requests of a run nobody watches: all that its hooks may send.
    pub(crate) requests: Vec<PlannedRequest>,
    /// Existing secrets of the environment the run may replace.
    replaceable: BTreeSet<String>,
    /// See `RunOptions::keep_existing_secrets`.
    pub(crate) keep_existing_secrets: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `run-<ms>-<8 hex digits>`: sorts by time and is a safe file name.
pub(crate) fn new_run_id() -> Result<String> {
    new_id("run")
}

/// Joins the log row of a send with those of the requests its hooks sent.
pub(crate) fn new_send_id() -> Result<String> {
    new_id("send")
}

fn new_id(kind: &str) -> Result<String> {
    let mut bytes = [0u8; 4];
    getrandom::getrandom(&mut bytes).map_err(|e| anyhow!("cannot create a {kind} id: {e}"))?;
    Ok(format!("{kind}-{:013}-{}", now_ms(), bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

impl RunScope {
    pub(crate) fn new(id: String, cookies: Option<Vec<StoredCookie>>) -> Self {
        Self { id, variables: Mutex::default(), visible: Mutex::default(), cookies: cookies.map(Mutex::new), stored: Mutex::default(), captured: Mutex::default(), approved: Vec::new(), requests: Vec::new(), replaceable: BTreeSet::new(), keep_existing_secrets: false }
    }

    /// The plan the sends are held to; the user said yes to all of `questions`, and to other values for the secrets `replaceable`.
    pub(crate) fn approve(&mut self, questions: &[SendQuestion], replaceable: BTreeSet<String>) {
        self.approved = questions.iter().map(ApprovedSend::of).collect();
        self.replaceable = replaceable;
    }

    /// Windows does not tell case apart, and neither does the tree.
    pub(crate) fn approved_request(&self, path: &ItemPath) -> Option<&PlannedRequest> {
        self.requests.iter().find(|planned| planned.path == *path).or_else(|| self.requests.iter().find(|planned| same_name(planned.path.as_str(), path.as_str())))
    }

    /// Whether such a send was part of the approved plan: the same saved request, method, destination, proxy and
    /// certificate, no further secret. What a variable changed meanwhile is asked about on its own.
    pub(crate) fn is_approved(&self, question: &SendQuestion) -> bool {
        let now = ApprovedSend::of(question);
        let captured: BTreeSet<String> = lock(&self.stored).iter().cloned().chain(lock(&self.variables).keys().cloned()).collect();
        self.approved.iter().any(|approved| approved.covers(&now, &captured))
    }

    /// Whether a capture may give the existing secret `name` another value without a question.
    pub(crate) fn may_replace(&self, name: &str) -> bool {
        self.replaceable.contains(name) || lock(&self.stored).contains(name)
    }

    /// Whether the secret `name`, which has a value, must stay as it was before the run.
    pub(crate) fn protects(&self, name: &str) -> bool {
        self.keep_existing_secrets && !lock(&self.stored).contains(name)
    }

    /// The run has just written the secret `name` of the environment.
    pub(crate) fn note_stored(&self, name: &str) {
        lock(&self.stored).insert(name.to_string());
    }

    /// The vault holds what the run has just captured as `name`.
    pub(crate) fn note_captured(&self, name: &str) {
        lock(&self.captured).insert(name.to_string());
    }

    /// What later requests of the run take from the vault (`send_target`).
    pub(crate) fn captured_names(&self) -> BTreeSet<String> {
        lock(&self.captured).clone()
    }

    pub(crate) fn set(&self, name: &str, value: &str) {
        lock(&self.visible).remove(name);
        lock(&self.variables).insert(name.to_string(), value.to_string());
    }

    /// `set` for a value agents may read.
    pub(crate) fn set_visible(&self, name: &str, value: &str) {
        self.set(name, value);
        lock(&self.visible).insert(name.to_string());
    }

    pub(crate) fn is_visible(&self, name: &str) -> bool {
        lock(&self.visible).contains(name)
    }

    /// The environment has a secret `name` now, which a visible one of the run must not hide.
    pub(crate) fn drop_visible(&self, name: &str) {
        if lock(&self.visible).remove(name) {
            lock(&self.variables).remove(name);
        }
    }

    pub(crate) fn variables(&self) -> VarMap {
        lock(&self.variables).clone()
    }

    /// The run's variables hide others of the same name. They are secret but for the visible ones.
    pub(crate) fn add_to(&self, scope: &mut Environment) {
        for (name, value) in self.variables() {
            scope.variables.retain(|v| v.key.trim() != name);
            scope.variables.push(EnvVar { secret: !self.is_visible(&name), ..EnvVar::new(name, value) });
        }
    }

    pub(crate) fn cookies(&self) -> Option<Vec<StoredCookie>> {
        self.cookies.as_ref().map(|jar| lock(jar).clone())
    }

    /// Whether the run keeps its cookies itself (and has taken these).
    pub(crate) fn store_cookies(&self, received: &[(Url, String)]) -> bool {
        let Some(jar) = &self.cookies else { return false };
        let (mut jar, now) = (lock(jar), now_ms());
        for cookie in received.iter().filter_map(|(url, header)| StoredCookie::from_header(header, url, now)) {
            accept(&mut jar, cookie, now);
        }
        true
    }
}
