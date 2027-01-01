//! Whether something without the user's yes takes effect all the same: the setting of its kind says Allow, and the user
//! has not revoked it at its place. Never stored as a yes, so with "Ask" it waits again. A place is one of a collection; a
//! revocation is kept in its vault. For what is asked here nothing about hosts, masks or policies changes.

use crate::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer, StoredApprovals, stored};
use crate::app_paths::now_ms;
use crate::dashboard_panel_store::PanelRef;
use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::request_hooks::HookPlace;
use crate::schedule_job::JobId;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What a decision is about, inside its collection. Names are folded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ApprovalPlace {
    kind: ApprovalKind,
    /// Path of the request or folder without the collection; empty = the collection, or it is about no item.
    item: String,
    /// Environment, name of a variable or panel, side of a hook.
    detail: String,
}

/// Part of the vault: revoked by the user, and when.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Revoked {
    place: ApprovalPlace,
    at_ms: u64,
}

/// `path` without its collection.
fn inside(path: &ItemPath) -> String {
    fold(&path.parts().skip(1).collect::<Vec<_>>().join("/"))
}

impl ApprovalPlace {
    fn new(kind: ApprovalKind, item: String, detail: String) -> Self {
        Self { kind, item, detail }
    }

    /// `None` = a request that is in no file.
    pub fn captures(request: Option<&ItemPath>) -> Self {
        Self::new(ApprovalKind::Captures, request.map(inside).unwrap_or_default(), String::new())
    }

    pub fn panel(name: &str) -> Self {
        Self::new(ApprovalKind::Schedules, String::new(), format!("panel {}", fold(name)))
    }

    fn command_line(folder: &ItemPath, environment: Option<&str>) -> Self {
        Self::new(ApprovalKind::CommandLine, inside(folder), fold(environment.unwrap_or_default()))
    }

    pub fn job(job: &JobId) -> Result<Self> {
        Ok(match job {
            JobId::Panel(id) => Self::panel(&id.name),
            JobId::Check(request) => Self::new(ApprovalKind::Schedules, inside(&ItemPath::parse(request)?), "check".into()),
            JobId::CommandLine { path, environment } => Self::command_line(&ItemPath::parse(path)?, environment.as_deref()),
        })
    }

    pub fn hook(place: &HookPlace) -> Self {
        Self::new(ApprovalKind::Hooks, fold(place.path()), format!("{:?} {}", place.slot(), place.is_request()))
    }

    pub fn hook_write(place: &HookPlace, environment: &str, name: &str) -> Self {
        Self::new(ApprovalKind::HookWrites, fold(place.path()), format!("{:?} {} {}/{name}", place.slot(), place.is_request(), fold(environment)))
    }

    pub fn secret(environment: &str, name: &str) -> Self {
        Self::new(ApprovalKind::SecretValues, String::new(), format!("{}/{}", fold(environment), name.trim()))
    }

    /// Of the whole collection: a variable or folder setting moves many requests at once.
    pub fn moved_requests() -> Self {
        Self::new(ApprovalKind::MovedRequests, String::new(), String::new())
    }

    pub fn kind(&self) -> ApprovalKind {
        self.kind
    }

    /// Whether a revocation here is one for `other` too: a folder of the command line covers those below it.
    fn covers(&self, other: &Self) -> bool {
        let below = self.kind == ApprovalKind::CommandLine && (self.item.is_empty() || other.item.starts_with(&format!("{}/", self.item)));
        self.kind == other.kind && self.detail == other.detail && (self.item == other.item || below)
    }

    /// The same after the environment `from` got the name `to`; `None` = it names another one or none.
    fn with_environment(&self, from: &str, to: &str) -> Option<Self> {
        let (from, to) = (fold(from), fold(to));
        let detail = match self.kind {
            ApprovalKind::CommandLine => (self.detail == from).then(|| to.clone())?,
            ApprovalKind::SecretValues => format!("{to}/{}", self.detail.strip_prefix(&format!("{from}/"))?),
            // Side and kind of the hook stand before it.
            ApprovalKind::HookWrites => {
                let mut parts = self.detail.splitn(3, ' ');
                let (slot, is_request, rest) = (parts.next()?, parts.next()?, parts.next()?);
                format!("{slot} {is_request} {to}/{}", rest.strip_prefix(&format!("{from}/"))?)
            }
            _ => return None,
        };
        Some(Self { detail, ..self.clone() })
    }

    /// The same after an item went from one path to another; `None` = it is about something else.
    fn moved(&self, from: &str, to: &str, is_request: bool) -> Option<Self> {
        let rest = self.item.strip_prefix(from).filter(|rest| rest.is_empty() || (!is_request && rest.starts_with('/')))?;
        (!from.is_empty() && !to.is_empty()).then(|| Self { item: format!("{to}{rest}"), ..self.clone() })
    }
}

/// The setting and what the user revoked in one collection, as they were when it was read.
#[derive(Clone)]
pub(crate) struct ApprovalDefaults {
    stored: StoredApprovals,
    revoked: Vec<Revoked>,
}

/// Nothing is known, so nothing is let through.
impl Default for ApprovalDefaults {
    fn default() -> Self {
        Self { stored: StoredApprovals { approvals: AgentApprovals::STRICT, ..Default::default() }, revoked: Vec::new() }
    }
}

impl ApprovalDefaults {
    pub fn read(data_dir: &Path, revoked: &[Revoked]) -> Self {
        Self { stored: stored(data_dir), revoked: revoked.to_vec() }
    }

    /// For something in a collection that has no vault yet.
    pub fn of_new_collection(ws: &Workspace) -> Self {
        Self::read(ws.data_dir(), &[])
    }

    /// Whatever was revoked.
    pub fn is_allowed(&self, kind: ApprovalKind) -> bool {
        self.stored.approvals.answer(kind) == DefaultAnswer::Allow
    }

    pub fn let_through(&self, place: &ApprovalPlace) -> bool {
        let since = self.stored.allowed_since_ms.get(&place.kind).copied().unwrap_or(0);
        self.is_allowed(place.kind) && !self.revoked.iter().any(|revoked| revoked.at_ms > since && revoked.place.covers(place))
    }
}

pub(crate) fn defaults_of(ws: &Workspace, collection: &str) -> Result<ApprovalDefaults> {
    if !crate::approvals_inbox_captures::has_store(ws, collection)? {
        return Ok(ApprovalDefaults::of_new_collection(ws));
    }
    Ok(TrustedCollection::open(ws, collection)?.approval_defaults())
}

/// The user pressed "Revoke": it waits, or is asked about, from now on.
pub(crate) fn revoke_place(ws: &Workspace, collection: &str, place: &ApprovalPlace) -> Result<()> {
    let since = stored(ws.data_dir()).allowed_since_ms.get(&place.kind).copied().unwrap_or(0);
    // Later than the press of "Allow", also within the same millisecond.
    let revoked = Revoked { place: place.clone(), at_ms: now_ms().max(since + 1) };
    TrustedCollection::open(ws, collection)?.update(|data| {
        data.revoked_defaults.retain(|known| known.place != *place);
        data.revoked_defaults.push(revoked);
    })?;
    bump_change_counter();
    Ok(())
}

/// For `VaultData::revoked_defaults`: the user has said yes at `place`, so the setting counts there again.
pub(crate) fn forget_revoked(revoked: &mut Vec<Revoked>, place: &ApprovalPlace) {
    revoked.retain(|known| known.place != *place);
}

/// The user renamed a panel.
pub(crate) fn rename_revoked_panel(ws: &Workspace, from: &PanelRef, to: &PanelRef) -> Result<()> {
    let (old, new) = (ApprovalPlace::panel(&from.name), ApprovalPlace::panel(&to.name));
    TrustedCollection::open(ws, &from.collection)?.update(|data| data.revoked_defaults.iter_mut().filter(|revoked| revoked.place == old).for_each(|revoked| revoked.place = new.clone()))
}

/// An environment got another name, by whomever: an agent could shake a revocation off with one otherwise.
pub(crate) fn rename_revoked_environment(ws: &Workspace, collection: &str, from: &str, to: &str) -> Result<()> {
    let trusted = TrustedCollection::open(ws, collection)?;
    if trusted.revoked_defaults().iter().all(|revoked| revoked.place.with_environment(from, to).is_none()) {
        return Ok(());
    }
    trusted.update(|data| {
        for revoked in &mut data.revoked_defaults {
            if let Some(place) = revoked.place.with_environment(from, to) {
                revoked.place = place;
            }
        }
    })
}

/// An item was renamed or moved, by whomever: what was revoked stays revoked at its new place.
pub(crate) fn move_revoked(ws: &Workspace, from: &ItemPath, to: &ItemPath, is_request: bool) -> Result<()> {
    let (old, new) = (inside(from), inside(to));
    if old == new || old.is_empty() || new.is_empty() || !crate::approvals_inbox_captures::has_store(ws, from.collection())? {
        return Ok(());
    }
    let source = TrustedCollection::open(ws, from.collection())?;
    let moved: Vec<Revoked> = source.revoked_defaults().iter().filter_map(|revoked| Some(Revoked { place: revoked.place.moved(&old, &new, is_request)?, at_ms: revoked.at_ms })).collect();
    if moved.is_empty() {
        return Ok(());
    }
    source.update(|data| data.revoked_defaults.retain(|revoked| revoked.place.moved(&old, &new, is_request).is_none()))?;
    TrustedCollection::open(ws, to.collection())?.update(|data| data.revoked_defaults.extend(moved))
}

#[cfg(test)]
mod tests {
    use super::{ApprovalDefaults, ApprovalPlace, Revoked};
    use crate::agent_approval_settings::{AgentApprovals, ApprovalKind, StoredApprovals};
    use crate::item_path::ItemPath;
    use crate::request_hooks::{HookPlace, HookSlot};

    fn path(text: &str) -> ItemPath {
        ItemPath::parse(text).unwrap()
    }

    #[test]
    fn a_revocation_covers_its_place_until_allow_is_chosen_again() {
        let place = ApprovalPlace::captures(Some(&path("shop/auth/Login")));
        let with = |since: u64| ApprovalDefaults { stored: StoredApprovals { approvals: AgentApprovals::RELAXED, allowed_since_ms: [(ApprovalKind::Captures, since)].into() }, revoked: vec![Revoked { place: place.clone(), at_ms: 10 }] };
        assert!(!with(0).let_through(&place) && !with(0).let_through(&ApprovalPlace::captures(Some(&path("shop/auth/login")))));
        assert!(with(0).let_through(&ApprovalPlace::captures(Some(&path("shop/auth/logout")))) && with(0).let_through(&ApprovalPlace::secret("dev", "token")));
        assert!(with(10).let_through(&place));
        assert!(!ApprovalDefaults::default().let_through(&place), "nothing known, nothing allowed");
    }

    #[test]
    fn a_folder_of_the_command_line_covers_those_below_it_with_the_same_environment() {
        let run = |folder: &str, environment: &str| ApprovalPlace::command_line(&path(folder), Some(environment));
        assert!(run("shop/smoke", "dev").covers(&run("shop/smoke/deep", "DEV")) && run("shop", "dev").covers(&run("shop/smoke", "dev")));
        assert!(!run("shop/smoke", "dev").covers(&run("shop/smoke2", "dev")) && !run("shop/smoke", "dev").covers(&run("shop/smoke", "prod")) && !run("shop/smoke/deep", "dev").covers(&run("shop/smoke", "dev")));
    }

    #[test]
    fn a_place_follows_the_item() {
        let place = ApprovalPlace::captures(Some(&path("shop/auth/login")));
        assert_eq!(place.moved("auth", "session", false), Some(ApprovalPlace::captures(Some(&path("shop/session/login")))));
        assert_eq!((place.moved("au", "x", false), place.moved("auth", "x", true), place.moved("", "x", false)), (None, None, None));
    }

    #[test]
    fn a_place_follows_the_environment() {
        let hook = HookPlace::request(&path("shop/auth/login"), HookSlot::After);
        let run = |environment: &str| ApprovalPlace::command_line(&path("shop/smoke"), Some(environment));
        let places = |environment: &str| [ApprovalPlace::secret(environment, "a/b"), ApprovalPlace::hook_write(&hook, environment, "token"), run(environment)];
        for (old, new) in places("Dev one").iter().zip(places("staging")) {
            assert_eq!(old.with_environment("dev ONE", "Staging"), Some(new));
            assert_eq!(old.with_environment("dev", "staging"), None);
        }
        assert_eq!(ApprovalPlace::moved_requests().with_environment("", "x"), None);
    }
}