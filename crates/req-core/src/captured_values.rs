//! What the app remembers about captures. In the vault: which field of which address was captured
//! once, so that it stays hidden when somebody (an agent) sends the same request without the
//! capture. In memory: values that are not (or no longer) in the vault, so that one that was only kept
//! for a run, or was replaced since, is still masked everywhere until the app ends.

use crate::caller_policy::Caller;
use crate::command_secret::MAX_KEPT_FOR;
use crate::cookie_session::add_cookie;
use crate::environment_store::Environment;
use crate::hook_engine_report::DERIVED;
use crate::name_match::same_name;
use crate::request_captures::{Capture, CaptureScope};
use crate::secret_mask::SecretSet;
use crate::secret_vault::VaultData;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const MAX_FIELDS: usize = 1000;

/// Part of the vault: a field whose value is a secret.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CapturedField {
    /// `POST https://api.test/login`, without the query.
    pub address: String,
    pub capture: Capture,
    /// An agent took the variable away, so the field hides its value without one, until the user ends that
    /// (`forget_fields_of_removed`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub after_removal: bool,
}

pub(crate) fn address_of(method: &str, url: &str) -> String {
    let url = Url::parse(url).map(|url| format!("{}{}", url.origin().ascii_serialization(), url.path())).unwrap_or_default();
    format!("{} {url}", method.to_ascii_uppercase())
}

/// The captures known for `address`. One into an environment counts as long as its variable is
/// there: the user ends it by deleting the variable, an agent cannot.
pub(crate) fn fields_of(data: &VaultData) -> Vec<CapturedField> {
    let is_secret = |name: &str| data.environments.values().any(|env| env.secrets.contains_key(name.trim()));
    data.captured_fields.iter().filter(|f| f.after_removal || f.capture.scope == CaptureScope::Run || is_secret(&f.capture.into)).cloned().collect()
}

pub(crate) fn remember_fields(ws: &Workspace, collection: &str, fields: Vec<CapturedField>) -> Result<()> {
    if fields.is_empty() {
        return Ok(());
    }
    TrustedCollection::open(ws, collection)?.update(|data| {
        for field in fields {
            if !data.captured_fields.contains(&field) {
                data.captured_fields.push(field);
            }
        }
        let surplus = data.captured_fields.len().saturating_sub(MAX_FIELDS);
        data.captured_fields.drain(..surplus);
    })
}

/// An agent took the secrets `names` away: what the user made the app hide stays hidden, for only the user ends that.
pub(crate) fn keep_fields_of_removed(ws: &Workspace, collection: &str, names: &[String]) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    TrustedCollection::open(ws, collection)?.update(|data| {
        let is_secret = |data: &VaultData, name: &str| data.environments.values().any(|env| env.secrets.contains_key(name));
        let gone: Vec<&String> = names.iter().filter(|name| !is_secret(data, name)).collect();
        for field in data.captured_fields.iter_mut().filter(|field| gone.iter().any(|name| field.capture.into.trim() == name.as_str())) {
            field.after_removal = true;
        }
    })
}

/// The user made the variables `names` visible or deleted them: what their fields answer is no secret any more. Values that
/// are only kept in memory go when the app ends.
pub(crate) fn forget_fields_of_removed(trusted: &TrustedCollection, names: &[String]) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    trusted.update(|data| data.captured_fields.retain(|field| !(field.after_removal && names.iter().any(|name| name == field.capture.into.trim()))))
}

/// On whose account a value is kept. Each has room of its own, so nobody can push out what somebody
/// else made the app hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keeper {
    /// Captures and cookies of an agent's sends. Nothing of it is dropped to make room: an agent whose
    /// room is full cannot send until its oldest values are `MIN_AGE` old (`has_room`).
    Agent,
    /// Those of the user and of approved schedules: the newest ones.
    User,
    /// Values of the vault that were replaced, such as a renewed OAuth token.
    Replaced,
    /// Every value a command secret had, also those the server no longer takes. The room is that of one variable, and
    /// for a day nothing is dropped, so new values never push out one that may still be in use.
    Command,
    /// Signatures and hashes that hooks made, each in several spellings. The oldest give way: the vault knows them all
    /// (`hook_made_values`).
    Hook,
}

impl Keeper {
    pub fn of(caller: Caller) -> Self {
        if caller.is_agent() { Self::Agent } else { Self::User }
    }

    fn limit(self) -> usize {
        match self {
            Self::Agent | Self::User => 2000,
            Self::Replaced | Self::Command | Self::Hook => 500,
        }
    }

    /// Whether a value of that age may be dropped to make room.
    fn gives_way(self, age: Duration) -> bool {
        match self {
            Self::Agent => age > MIN_AGE,
            Self::Command => age > MAX_KEPT_FOR,
            Self::User | Self::Replaced | Self::Hook => true,
        }
    }
}

const MIN_AGE: Duration = Duration::from_secs(12 * 60 * 60);

struct Kept {
    root: PathBuf,
    /// Empty for a request without one.
    collection: String,
    name: String,
    value: String,
    cookie: bool,
    keeper: Keeper,
    at: Instant,
}

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

fn kept() -> MutexGuard<'static, Vec<Kept>> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a value belongs.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    pub ws: &'a Workspace,
    pub collection: Option<&'a str>,
    pub keeper: Keeper,
}

impl Place<'_> {
    fn holds(&self, kept: &Kept) -> bool {
        kept.root == self.ws.root() && kept.keeper == self.keeper && same_name(&kept.collection, self.collection.unwrap_or_default())
    }

    fn keep(&self, name: &str, value: &str, cookie: bool) {
        let mut all = kept();
        // Seen again: it is among the newest.
        all.retain(|k| !(self.holds(k) && k.name == name && k.value == value));
        all.push(Kept { root: self.ws.root().to_path_buf(), collection: self.collection.unwrap_or_default().to_string(), name: name.to_string(), value: value.to_string(), cookie, keeper: self.keeper, at: Instant::now() });
        let same_room = |k: &Kept| self.holds(k) && (self.keeper != Keeper::Command || k.name == name);
        let mut surplus = all.iter().filter(|k| same_room(k)).count().saturating_sub(self.keeper.limit());
        all.retain(|k| {
            let drops = surplus > 0 && same_room(k) && self.keeper.gives_way(k.at.elapsed());
            surplus -= usize::from(drops);
            !drops
        });
    }

    pub fn keep_value(&self, name: &str, value: &str) {
        self.keep(name, value, false);
    }

    /// Signatures and hashes a hook made. When this fails they must not leave the app.
    pub fn keep_signatures<'v>(&self, made: impl Iterator<Item = &'v String> + Clone) -> Result<()> {
        let place = Place { keeper: Keeper::Hook, ..*self };
        made.clone().for_each(|value| place.keep_value(DERIVED, value));
        let Some(collection) = self.collection.filter(|_| made.clone().next().is_some()) else { return Ok(()) };
        TrustedCollection::open(self.ws, collection)?.remember_signatures(made).context("what the hook made could not be kept hidden")
    }

    /// A cookie of a run's own jar.
    pub fn keep_cookie(&self, name: &str, value: &str) {
        self.keep(name, value, true);
    }
}

/// An agent gives the secret `name` of `before` another value: the old one may still stand in requests and
/// answers, so it stays hidden until the app ends.
pub(crate) fn keep_replaced_secret(ws: &Workspace, collection: &str, before: Option<&Environment>, name: &str) {
    for old in before.iter().flat_map(|env| &env.variables).filter(|v| v.secret && v.key.trim() == name.trim() && !v.value.is_empty()) {
        Place { ws, collection: Some(collection), keeper: Keeper::Replaced }.keep_value(name.trim(), &old.value);
    }
}

/// Whether an agent's next send may add values; see `Keeper::Agent`. Counted for the workspace, since
/// an agent can make as many collections as it likes.
pub(crate) fn has_room(ws: &Workspace) -> bool {
    kept().iter().filter(|k| k.keeper == Keeper::Agent && k.root == ws.root() && k.at.elapsed() <= MIN_AGE).count() < Keeper::Agent.limit()
}

/// Of all collections: a value may come back through another one.
pub(crate) fn mask_kept(ws: &Workspace, mask: &mut SecretSet) {
    let all = kept();
    let (cookies, values): (Vec<_>, Vec<_>) = all.iter().filter(|k| k.root == ws.root()).partition(|k| k.cookie);
    mask.add_all(values.into_iter().map(|k| (k.name.as_str(), k.value.as_str())));
    cookies.into_iter().for_each(|k| add_cookie(mask, &k.name, &k.value));
}

/// What is kept for one collection, as (name, value).
pub(crate) fn kept_values(ws: &Workspace, collection: Option<&str>) -> Vec<(String, String)> {
    let here = |k: &&Kept| k.root == ws.root() && !k.cookie && same_name(&k.collection, collection.unwrap_or_default());
    kept().iter().filter(here).map(|k| (k.name.clone(), k.value.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::{Duration, Keeper, MAX_KEPT_FOR, Place, has_room, kept_values, mask_kept};
    use crate::secret_mask::SecretSet;
    use crate::workspace_store::Workspace;

    fn workspace(name: &str) -> Workspace {
        Workspace::open(std::env::temp_dir().join(format!("req-kept-{name}-{}", std::process::id()))).unwrap()
    }

    /// N8: whatever is captured afterwards, a renewed token and the values of others stay hidden.
    #[test]
    fn values_of_one_keeper_never_push_out_those_of_another() {
        let ws = workspace("rings");
        let place = |keeper| Place { ws: &ws, collection: Some("shop"), keeper };
        place(Keeper::Replaced).keep_value("oauth_access_token", "old-access-token-1");
        place(Keeper::Agent).keep_value("session", "first-agent-value-1");
        for i in 0..2100 {
            place(Keeper::User).keep_value("n", &format!("user-value-{i:05}"));
            place(Keeper::Agent).keep_value("n", &format!("agent-value-{i:05}"));
        }
        let mut mask = SecretSet::default();
        mask_kept(&ws, &mut mask);
        let text = "old-access-token-1 first-agent-value-1 agent-value-00000 user-value-02099";
        assert_eq!(mask.mask(text), "{{oauth_access_token}} {{session}} {{n}} {{n}}");
        assert!(!has_room(&ws), "the agent has to stop instead");
        let _ = std::fs::remove_dir_all(ws.root());
    }

    /// Two panels on one project, each with a Workspace: what one keeps is hidden in the other. A root in
    /// another spelling counts as another place, so the app opens a folder with one spelling only (`open_projects`).
    #[test]
    fn a_kept_value_is_masked_for_the_same_root() {
        let ws = workspace("panels");
        Place { ws: &ws, collection: Some("shop"), keeper: Keeper::User }.keep_value("session", "value-of-panel-one");
        let masked = |ws: &Workspace| {
            let mut mask = SecretSet::default();
            mask_kept(ws, &mut mask);
            mask.mask("value-of-panel-one")
        };
        assert_eq!(masked(&Workspace::open(ws.root()).unwrap()), "{{session}}");
        let other_spelling = ws.root().to_string_lossy().to_uppercase();
        assert_eq!(masked(&Workspace::open(other_spelling).unwrap()), "value-of-panel-one");
        let _ = std::fs::remove_dir_all(ws.root());
    }

    /// R5-2: a server that always refuses makes a new value again and again, and the first may still be valid.
    #[test]
    fn a_flood_pushes_no_value_of_a_command_out() {
        let ws = workspace("flood");
        let place = Place { ws: &ws, collection: Some("shop"), keeper: Keeper::Command };
        place.keep_value("token", "still-valid-value-1");
        place.keep_value("other", "only-value-of-other");
        (0..1500).for_each(|i| place.keep_value("token", &format!("value-of-run-{i:05}")));
        let mut mask = SecretSet::default();
        mask_kept(&ws, &mut mask);
        assert!(!Keeper::Command.gives_way(MAX_KEPT_FOR) && Keeper::Command.gives_way(MAX_KEPT_FOR + Duration::from_secs(1)));
        assert_eq!(mask.mask("still-valid-value-1 only-value-of-other value-of-run-00000"), "{{token}} {{other}} {{token}}");
        let _ = std::fs::remove_dir_all(ws.root());
    }

    #[test]
    fn a_name_is_filled_in_from_its_own_collection_only() {
        let ws = workspace("own");
        Place { ws: &ws, collection: Some("shop"), keeper: Keeper::User }.keep_value("session", "value-of-the-shop");
        assert_eq!(kept_values(&ws, Some("Shop")), [("session".to_string(), "value-of-the-shop".to_string())]);
        assert!(kept_values(&ws, Some("other")).is_empty() && kept_values(&ws, None).is_empty());
        let _ = std::fs::remove_dir_all(ws.root());
    }
}
