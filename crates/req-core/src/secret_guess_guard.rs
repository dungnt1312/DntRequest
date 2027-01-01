//! Masking by value can be turned around: whatever an agent writes that comes back as `{{pin}}` was
//! the PIN. So a secret's value inside something an agent wrote (tool arguments, an inline
//! request, the answer of a server that only echoes) is refused with one fixed text instead of
//! being masked, the user is told, and after a few hits the agent can no longer send, write or delete. The user
//! unlocks it, or time does unless the value is short (`secret_guess_hits`). A comparison with a short secret that says no (`note_candidate`) counts as well, once
//! per value tried, and so does storing one as a secret (`note_stored`). One yes / no per call is left; see
//! "Limits" in `docs/system-architecture.md`.

use crate::caller_policy::Caller;
use crate::secret_guess_hits::Hits;
pub use crate::secret_guess_hits::MAX_HITS;
use crate::secret_mask::SecretSet;
use crate::workspace_store::Workspace;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A locked agent that goes on calling is reported again at most this often.
const REMIND_EVERY: Duration = Duration::from_secs(30);

/// The same text whichever secret it was. Where it stood is said after it, as far as `refusal` may.
pub const GUESS_REFUSED: &str = "Refused: this call contains, written out or put together, a value the user keeps secret. Use {{name}} of the variable instead. Repeated attempts lock the tools.";
/// The start of every answer to a locked agent; see `locked_text`.
pub const GUESS_LOCKED: &str = "Refused: these tools are locked because several calls contained secret values.";
pub const RESPONSE_WITHHELD: &str = "(response withheld: it contains, written out, a value the user keeps secret, and the host is not on the collection's allowed hosts)";

/// What `left` more hits mean.
pub(crate) fn left_text(left: u32) -> String {
    match left {
        0 => "The tools that send, write or delete are locked now; the user can unlock them in the app, under Settings > MCP server.".to_string(),
        1 => "1 more such call locks the tools.".to_string(),
        left => format!("{left} more such calls lock the tools."),
    }
}

/// The refusal of a call that was a hit, `left` more of which lock the tools. `argument`: where it stood, as
/// `argument_place` says it, which never is one of several places the agent made up itself.
pub(crate) fn refusal(left: u32, argument: Option<&str>) -> String {
    let place = argument.map(|argument| format!(" It is in the argument {argument}.")).unwrap_or_default();
    format!("{GUESS_REFUSED}{place} {}", left_text(left))
}

/// The answer to a call that is turned away.
pub(crate) fn locked_text(reads: bool) -> String {
    let rest = if reads { "" } else { " Tools that only read still work." };
    format!("{GUESS_LOCKED} The user can unlock them in the app, under Settings > MCP server.{rest} Do not retry now.")
}

/// A variable whose value an agent used, for the user only.
#[derive(Clone, Copy)]
pub(crate) struct HitSecret<'a> {
    name: &'a str,
    collection: Option<&'a str>,
    /// Whether time may take the hit off the count.
    forgivable: bool,
}

impl<'a> HitSecret<'a> {
    /// `secrets`: where `name` was found. One it does not have counts as short.
    pub fn of(secrets: &SecretSet, name: &'a str, collection: Option<&'a str>) -> Self {
        Self { name, collection, forgivable: secrets.is_forgivable(name) }
    }
}

/// What the agent did with the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    /// It stood in a call or an answer, which was refused or withheld.
    Refused,
    /// It was given to a variable as its secret value, which is let through; short enough to be a guess, so it counts.
    StoredShort,
    /// The same with a long one, which does not count.
    StoredLong,
}

/// For the user: names the caller, never the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuessAlert {
    /// The project whose secret it was, for `unlock_agents`.
    pub root: PathBuf,
    pub caller: Caller,
    /// Variable that was hit.
    pub name: String,
    /// The collection it belongs to, where that is known.
    pub collection: Option<String>,
    pub kind: HitKind,
    pub locked: bool,
}

#[derive(Default)]
struct State {
    /// Per workspace folder and caller, for this run of the app.
    hits: BTreeMap<(PathBuf, String), Hits>,
    alerts: Vec<GuessAlert>,
    /// Hashes of secret name and value tried, so that one check run every day is one guess.
    candidates: BTreeSet<(PathBuf, String, u64)>,
}

static STATE: Mutex<State> = Mutex::new(State { hits: BTreeMap::new(), alerts: Vec::new(), candidates: BTreeSet::new() });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(ws: &Workspace, caller: Caller) -> (PathBuf, String) {
    (ws.root().to_path_buf(), caller.to_string())
}

/// Counts and reports a refused call. Returns how many more lock the tools at the latest, for `refusal`.
pub(crate) fn note_hit(ws: &Workspace, caller: Caller, secret: HitSecret) -> u32 {
    count_hit(&mut state(), ws, caller, secret, HitKind::Refused)
}

fn count_hit(state: &mut State, ws: &Workspace, caller: Caller, secret: HitSecret, kind: HitKind) -> u32 {
    let now = Instant::now();
    let hits = state.hits.entry(key(ws, caller)).or_insert_with(|| Hits::new(caller, now));
    hits.add(now, secret.forgivable);
    (hits.name, hits.collection) = (secret.name.to_string(), secret.collection.map(String::from));
    let alert = GuessAlert { root: ws.root().to_path_buf(), caller, name: hits.name.clone(), collection: hits.collection.clone(), kind, locked: hits.locked() };
    let left = MAX_HITS.saturating_sub(hits.count());
    state.alerts.push(alert);
    left
}

/// An agent stores `value`, which is the secret `secret` already, as a secret of its own. How its variable is masked
/// from now on can show it. So the user hears of it, and a `short` one counts: once per value, however often it is
/// stored. Then the agent has to be told, since it cannot know why its tools are locked later: `Some` = so many more
/// hits lock them. Of a long one it hears nothing.
pub(crate) fn note_stored(ws: &Workspace, caller: Caller, secret: HitSecret, value: &str, short: bool) -> Option<u32> {
    let mut hash = DefaultHasher::new();
    ("stored", value).hash(&mut hash);
    let (root, by) = key(ws, caller);
    let mut state = state();
    if !state.candidates.insert((root, by, hash.finish())) {
        return None;
    }
    if short {
        return Some(count_hit(&mut state, ws, caller, secret, HitKind::StoredShort));
    }
    let (name, collection) = (secret.name.to_string(), secret.collection.map(String::from));
    state.alerts.push(GuessAlert { root: ws.root().to_path_buf(), caller, name, collection, kind: HitKind::StoredLong, locked: false });
    None
}

fn reminder_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.duration_since(last) >= REMIND_EVERY)
}

/// Whether a call has to be turned away because its caller is locked. The user hears of it again now and then: the
/// message with "Unlock" may have been closed or pushed out by others. `reads`: its tool only reads.
pub(crate) fn turns_away(ws: &Workspace, caller: Caller, reads: bool) -> bool {
    let (mut state, now) = (state(), Instant::now());
    let Some(hits) = state.hits.get_mut(&key(ws, caller)).map(|hits| hits.at(now)).filter(|hits| hits.turns_away(reads)) else { return false };
    if reminder_due(hits.reminded, now) {
        hits.reminded = Some(now);
        let (name, collection) = (hits.name.clone(), hits.collection.clone());
        state.alerts.push(GuessAlert { root: ws.root().to_path_buf(), caller, name, collection, kind: HitKind::Refused, locked: true });
    }
    true
}

/// An agent is about to learn whether `candidate` is `secret`. `false` = it must not: the
/// agent is locked, maybe by this very try.
pub(crate) fn note_candidate(ws: &Workspace, caller: Caller, secret: HitSecret, candidate: &str) -> bool {
    let mut hash = DefaultHasher::new();
    (secret.name, candidate).hash(&mut hash);
    let (root, by) = key(ws, caller);
    if state().candidates.insert((root, by, hash.finish())) {
        note_hit(ws, caller, secret);
    }
    !is_locked(ws, caller)
}

/// Whether the tools that send, write or delete are locked.
pub fn is_locked(ws: &Workspace, caller: Caller) -> bool {
    state().hits.get_mut(&key(ws, caller)).is_some_and(|hits| hits.at(Instant::now()).locked())
}

/// Who is locked now, and in which project.
pub fn locked_agents() -> Vec<(PathBuf, Caller)> {
    let now = Instant::now();
    state().hits.iter_mut().filter_map(|((root, _), hits)| hits.at(now).locked().then(|| (root.clone(), hits.caller))).collect()
}

/// For the button of the user only, never for a tool. The user lets the agents of the project in `root` go on; those of others stay locked. Returns who was locked there.
pub fn unlock_agents(root: &Path) -> Vec<Caller> {
    let (mut state, now) = (state(), Instant::now());
    let unlocked = state.hits.iter_mut().filter_map(|((of, _), hits)| (of == root && hits.at(now).locked()).then_some(hits.caller)).collect();
    state.hits.retain(|(of, _), _| of != root);
    // Not shown yet, and no longer true.
    state.alerts.retain(|alert| alert.root != root || !alert.locked);
    unlocked
}

/// Alerts not shown yet; the UI polls this.
pub fn take_alerts() -> Vec<GuessAlert> {
    std::mem::take(&mut state().alerts)
}

#[cfg(test)]
mod tests {
    use super::{HitSecret, MAX_HITS, REMIND_EVERY, is_locked, locked_agents, note_hit, reminder_due, take_alerts, unlock_agents};
    use crate::caller_policy::Caller;
    use crate::secret_mask::SecretSet;
    use crate::workspace_store::Workspace;
    use std::time::{Duration, Instant};

    #[test]
    fn a_reminder_is_due_again_after_a_while() {
        let start = Instant::now();
        assert!(reminder_due(None, start) && reminder_due(Some(start), start + REMIND_EVERY));
        assert!(!reminder_due(Some(start), start + REMIND_EVERY - Duration::from_millis(1)));
    }

    #[test]
    fn a_hit_is_forgivable_only_for_a_secret_known_to_be_long() {
        let mut secrets = SecretSet::default();
        secrets.add("pin", "4711");
        secrets.add("token", "a-long-token-value");
        assert_eq!(["pin", "token", "other"].map(|name| HitSecret::of(&secrets, name, None).forgivable), [false, true, false]);
    }

    #[test]
    fn an_alert_unlocks_its_own_project() {
        let dir = std::env::temp_dir().join(format!("req-guess-projects-{}", std::process::id()));
        let [shop, billing] = ["shop", "billing"].map(|name| Workspace::open(dir.join(name)).unwrap());
        for ws in [&shop, &billing] {
            let left: Vec<u32> = (0..MAX_HITS).map(|_| note_hit(ws, Caller::Mcp, HitSecret::of(&SecretSet::default(), "pin", None))).collect();
            assert_eq!(left, [4, 3, 2, 1, 0]);
        }
        // Other tests of this program may have caused alerts of their own.
        let alerts: Vec<_> = take_alerts().into_iter().filter(|alert| alert.root.starts_with(&dir)).collect();
        assert_eq!(alerts.iter().filter(|alert| alert.locked).map(|alert| alert.root.as_path()).collect::<Vec<_>>(), [shop.root(), billing.root()]);
        let locked: Vec<_> = locked_agents().into_iter().filter(|(root, _)| root.starts_with(&dir)).collect();
        assert_eq!(locked.len(), 2);
        assert!([&shop, &billing].iter().all(|ws| locked.contains(&(ws.root().to_path_buf(), Caller::Mcp))));
        let last = alerts.last().unwrap();
        unlock_agents(&last.root);
        assert!(is_locked(&shop, Caller::Mcp) && !is_locked(&billing, Caller::Mcp));
        unlock_agents(shop.root());
        assert!(!is_locked(&shop, Caller::Mcp));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
