//! What the Approvals inbox would forget otherwise: command line runs that were refused, sends that were
//! blocked by the allowed hosts, and questions of agents nobody answered in time. Kept per workspace in
//! `<data dir>/vault/approvals-inbox.dat` (DPAPI): names, hashes and masked texts only, no value of a secret. A
//! record only informs and allows nothing, but for the yes the user gives to an unanswered question (`one_time_pass`).
//! None is written on somebody's word: each one is noted by the code that refused.

use crate::agent_written_addresses::{AgentHosts, note_tried};
use crate::app_paths::{now_ms, write_file_atomic};
use crate::approvals_let_through::AllowedAction;
use crate::caller_policy::Caller;
use crate::damaged_file_keeper::keep_damaged;
use crate::egress_guard::written_out;
use crate::error_log;
use crate::name_match::same_name;
use crate::one_time_pass::ShownRow;
use crate::send_record::MaskedSendRecord;
use crate::trusted_collection_store::root_key;
use crate::vault_process_lock::lock_for;
use crate::waiting_records::WaitingNotes;
use crate::windows_dpapi_secret::{protect, unprotect};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

static WRITE: Mutex<()> = Mutex::new(());

const KEEP_MS: u64 = 14 * 24 * 60 * 60 * 1000;
/// Per kind, for blocked sends per kind of caller; the oldest ones go.
const MAX_RECORDS: usize = 50;
/// What the setting let through, for a day: the user may want to see more of it than of what was refused.
const MAX_ALLOWED: usize = 500;
/// An agent may write very long addresses.
const MAX_TEXT_CHARS: usize = 300;

/// Something that happened, once or again and again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Noted<T> {
    /// Never used twice in a workspace.
    pub id: u64,
    /// The last time.
    pub at_ms: u64,
    pub times: u32,
    /// As it was the last time.
    pub what: T,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct RefusedRun {
    pub folder: String,
    pub environment: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct BlockedSend {
    pub collection: Option<String>,
    pub item_path: Option<String>,
    /// The entry of the allowed hosts that would have let it through; see `SendOutcome::Blocked`.
    pub host: Option<String>,
    pub reason: String,
    pub caller: Caller,
    /// See `SendContext::caller_detail`.
    #[serde(default)]
    pub caller_detail: Option<String>,
    /// Names of the secrets it carried. `None` = not kept yet when this was noted.
    #[serde(default)]
    pub secrets: Option<Vec<String>>,
    /// An agent has tried this host before `caller` did.
    #[serde(default)]
    agent_before: bool,
}

impl BlockedSend {
    /// A later try of the user does not make a host that an agent brought up the user's idea.
    pub fn by_agent(&self) -> bool {
        self.agent_before || self.caller.is_agent()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct UnansweredQuestion {
    pub caller: Caller,
    #[serde(default)]
    pub client: Option<String>,
    pub collection: Option<String>,
    pub environment: Option<String>,
    /// The request, or with `folder` the folder of a run.
    pub item_path: Option<String>,
    pub folder: bool,
    /// `POST {{base}}/login`
    pub what: String,
    /// Where it would have gone.
    pub destination: String,
    /// What a yes to it would be bound to (`one_time_pass`). `None` = it cannot be allowed later.
    #[serde(default)]
    pub key: Option<String>,
    /// What the user was asked, to be read before that yes.
    #[serde(default)]
    pub shown: Vec<ShownRow>,
    /// The user has said yes: the same call passes once until then.
    #[serde(default)]
    pub pass_until_ms: Option<u64>,
}

/// A hook wanted to write a variable the user has not confirmed yet (`hook_write_approvals`). Without the value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct HookWrite {
    pub collection: String,
    /// `HookPlace::key`
    pub place: String,
    pub script: String,
    pub environment: String,
    pub name: String,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Records {
    last_id: u64,
    pub runs: Vec<Noted<RefusedRun>>,
    pub blocked: Vec<Noted<BlockedSend>>,
    pub unanswered: Vec<Noted<UnansweredQuestion>>,
    pub hook_writes: Vec<Noted<HookWrite>>,
    /// See `approvals_let_through`.
    pub allowed: Vec<Noted<AllowedAction>>,
    /// Since when something is in effect without a yes, by hash. Not dropped with the records above.
    pub let_through_since: BTreeMap<String, u64>,
    /// Git folder the user does not want to be reminded of.
    pub quiet_repository: Option<String>,
    /// Not dropped with the records above.
    pub agent_hosts: AgentHosts,
    /// Why captures and value panels wait. Not dropped either.
    pub waiting: WaitingNotes,
}

fn short(text: &str) -> String {
    match text.char_indices().nth(MAX_TEXT_CHARS) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_string(),
    }
}

fn note<T>(list: &mut Vec<Noted<T>>, last_id: &mut u64, what: T, same: impl Fn(&T, &T) -> bool) {
    note_up_to(MAX_RECORDS, list, last_id, what, same);
}

fn note_up_to<T>(most: usize, list: &mut Vec<Noted<T>>, last_id: &mut u64, what: T, same: impl Fn(&T, &T) -> bool) {
    let known = list.iter().position(|noted| same(&noted.what, &what)).map(|index| list.remove(index));
    let (id, times) = known.map_or_else(
        || {
            *last_id += 1;
            (*last_id, 1)
        },
        |known| (known.id, known.times.saturating_add(1)),
    );
    list.push(Noted { id, at_ms: now_ms(), times, what });
    list.drain(..list.len().saturating_sub(most));
}

fn drop_old<T>(list: &mut Vec<Noted<T>>) {
    let oldest = now_ms().saturating_sub(KEEP_MS);
    list.retain(|noted| noted.at_ms >= oldest);
}

impl Records {
    pub(crate) fn note_allowed(&mut self, action: AllowedAction) {
        let same = |a: &AllowedAction, b: &AllowedAction| (&a.collection, &a.place, &a.what, a.caller, &a.client) == (&b.collection, &b.place, &b.what, b.caller, &b.client);
        // The first time is in the activity log already, as far as it is said there.
        let logged = self.allowed.iter().any(|noted| same(&noted.what, &action) && noted.what.in_call);
        note_up_to(MAX_ALLOWED, &mut self.allowed, &mut self.last_id, AllowedAction { in_call: action.in_call || logged, ..action }, same);
    }

    fn drop_old(&mut self) {
        drop_old(&mut self.runs);
        drop_old(&mut self.blocked);
        drop_old(&mut self.unanswered);
        drop_old(&mut self.hook_writes);
        let yesterday = now_ms().saturating_sub(24 * 60 * 60 * 1000);
        self.allowed.retain(|noted| noted.at_ms >= yesterday);
    }
}

type AllRecords = BTreeMap<String, Records>;

fn file_of(ws: &Workspace) -> PathBuf {
    ws.data_dir().join("vault").join("approvals-inbox.dat")
}

/// `None`: there is no file.
fn read_blob(ws: &Workspace) -> Result<Option<Vec<u8>>> {
    match std::fs::read(file_of(ws)) {
        Ok(blob) => Ok(Some(blob)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("cannot read what was refused earlier"),
    }
}

fn open_blob(blob: &[u8]) -> Result<AllRecords> {
    let plain = unprotect(blob).context("cannot decrypt what was refused earlier")?;
    serde_json::from_slice(&plain).map_err(|_| anyhow!("the file of refused runs and sends is damaged"))
}

fn read_all(ws: &Workspace) -> Result<AllRecords> {
    read_blob(ws)?.map_or_else(|| Ok(AllRecords::new()), |blob| open_blob(&blob))
}

/// Those of this workspace, not older than two weeks.
pub(crate) fn read_records(ws: &Workspace) -> Result<Records> {
    let mut records = read_all(ws)?.remove(&root_key(ws)?).unwrap_or_default();
    records.drop_old();
    Ok(records)
}

/// Re-reads under the lock: the command line is a second process.
pub(crate) fn edit_records(ws: &Workspace, edit: impl FnOnce(&mut Records)) -> Result<()> {
    let (file, key) = (file_of(ws), root_key(ws)?);
    let _guard = lock_for(&file, &WRITE)?;
    // One that cannot be read now is left alone. One that cannot be understood must not keep the inbox from working, but
    // Windows may only refuse to decrypt it today, so it is kept.
    let mut all = match read_blob(ws)? {
        Some(blob) => match open_blob(&blob) {
            Ok(all) => all,
            Err(error) => {
                error_log::note_error("the notes of Approvals could not be understood and start anew", error.as_ref());
                keep_damaged(&file, &blob).context("cannot keep the damaged file of what was refused")?;
                AllRecords::new()
            }
        },
        None => AllRecords::new(),
    };
    edit(all.entry(key).or_default());
    all.values_mut().for_each(Records::drop_old);
    let blob = protect(&serde_json::to_vec(&all)?).context("cannot encrypt what was refused")?;
    write_file_atomic(&file, &blob).context("cannot note what was refused")
}

/// Changes with every record, also one of the command line. For a view that polls.
pub fn records_changed_at(ws: &Workspace) -> Option<SystemTime> {
    std::fs::metadata(file_of(ws)).and_then(|meta| meta.modified()).ok()
}

/// A command line run without the user's yes, let through by the setting.
pub(crate) fn note_run_once(ws: &Workspace, folder: &str, environment: Option<&str>) -> Result<()> {
    let known = |run: &RefusedRun| same_name(&run.folder, folder) && same_name(run.environment.as_deref().unwrap_or_default(), environment.unwrap_or_default());
    if read_records(ws)?.runs.iter().any(|noted| known(&noted.what)) { Ok(()) } else { note_refused_run(ws, folder, environment) }
}

/// A command line run was refused because the user has not approved it.
pub(crate) fn note_refused_run(ws: &Workspace, folder: &str, environment: Option<&str>) -> Result<()> {
    let run = RefusedRun { folder: folder.to_string(), environment: environment.map(String::from) };
    let same = |a: &RefusedRun, b: &RefusedRun| same_name(&a.folder, &b.folder) && same_name(a.environment.as_deref().unwrap_or_default(), b.environment.as_deref().unwrap_or_default());
    edit_records(ws, |records| note(&mut records.runs, &mut records.last_id, run, same))
}

/// The send of `record` was blocked; one record per host, with the last send that tried.
pub(crate) fn note_blocked_send(ws: &Workspace, record: &MaskedSendRecord, caller_detail: Option<&str>, reason: &str, host: Option<&str>, secrets: &[String]) -> Result<()> {
    let mut blocked = BlockedSend {
        collection: record.collection.clone(),
        item_path: record.item_path.clone(),
        host: host.map(short),
        reason: short(reason),
        caller: record.caller,
        caller_detail: caller_detail.map(short),
        secrets: Some(secrets.iter().map(|name| short(name)).collect()),
        agent_before: false,
    };
    let same = |a: &BlockedSend, b: &BlockedSend| a.collection == b.collection && a.host == b.host && (a.host.is_some() || a.reason == b.reason);
    edit_records(ws, |records| {
        if let Some(host) = host.and_then(written_out).filter(|_| blocked.caller.is_agent()) {
            note_tried(records, &host.host_and_port, blocked.caller, blocked.caller_detail.as_deref());
        }
        let known = blocked.host.as_deref().and_then(written_out).is_some_and(|host| records.agent_hosts.tried(&host.host_and_port));
        blocked.agent_before = known || records.blocked.iter().any(|noted| same(&noted.what, &blocked) && noted.what.by_agent());
        // One list for agents and one for everybody else, so that nobody pushes out what the other was refused.
        let (mut own, others): (Vec<_>, Vec<_>) = std::mem::take(&mut records.blocked).into_iter().partition(|noted| same(&noted.what, &blocked) || noted.what.caller.is_agent() == blocked.caller.is_agent());
        note(&mut own, &mut records.last_id, blocked, same);
        own.extend(others);
        own.sort_by_key(|noted| (noted.at_ms, noted.id));
        records.blocked = own;
    })
}

/// For one that is stored without a yes: a send must not write the file each time.
pub(crate) fn note_hook_write_once(ws: &Workspace, write: HookWrite) -> Result<()> {
    if read_records(ws)?.hook_writes.iter().any(|noted| noted.what == write) { Ok(()) } else { note_hook_write(ws, write) }
}

pub(crate) fn note_hook_write(ws: &Workspace, write: HookWrite) -> Result<()> {
    // Another text of the script takes the place of the one before.
    let same = |a: &HookWrite, b: &HookWrite| HookWrite { script: String::new(), ..a.clone() } == HookWrite { script: String::new(), ..b.clone() };
    edit_records(ws, |records| note(&mut records.hook_writes, &mut records.last_id, write, same))
}

/// See `one_time_pass::note_unanswered_question`. The same question once more takes the place of the one before, and a yes
/// that was not used in time goes with that.
pub(crate) fn note_unanswered(ws: &Workspace, question: UnansweredQuestion) -> Result<()> {
    let question = UnansweredQuestion { what: short(&question.what), destination: short(&question.destination), ..question };
    let bare = |q: &UnansweredQuestion| UnansweredQuestion { shown: Vec::new(), pass_until_ms: None, ..q.clone() };
    edit_records(ws, |records| note(&mut records.unanswered, &mut records.last_id, question, |a, b| bare(a) == bare(b)))
}

#[cfg(test)]
mod tests {
    use super::{KEEP_MS, MAX_RECORDS, Noted, drop_old, file_of, note, note_refused_run, read_records, short};
    use crate::app_paths::now_ms;
    use crate::workspace_store::Workspace;

    #[cfg(windows)]
    #[test]
    fn records_that_cannot_be_read_are_not_wiped() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("req-inbox-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ws = Workspace::open(dir.join("ws")).unwrap().with_data_dir(dir.join("data"));
        note_refused_run(&ws, "shop", None).unwrap();
        let (file, stored) = (file_of(&ws), std::fs::read(file_of(&ws)).unwrap());
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert!(note_refused_run(&ws, "other", None).is_err());
        drop(held);
        assert_eq!(std::fs::read(&file).unwrap(), stored);

        // As a copy from another computer: nothing here can decrypt it.
        std::fs::write(&file, "another computer").unwrap();
        note_refused_run(&ws, "other", None).unwrap();
        assert_eq!(read_records(&ws).unwrap().runs.len(), 1);
        let kept = std::fs::read_dir(file.parent().unwrap()).unwrap().map(|entry| entry.unwrap().path()).find(|path| path.to_string_lossy().contains("approvals-inbox.damaged-"));
        assert_eq!(std::fs::read(kept.unwrap()).unwrap(), b"another computer");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_same_thing_is_counted_and_ids_are_never_used_twice() {
        let (mut list, mut last) = (Vec::new(), 0);
        for what in ["a", "b", "a"] {
            note(&mut list, &mut last, what, |a, b| a == b);
        }
        assert_eq!(list.iter().map(|n: &Noted<&str>| (n.id, n.times, n.what)).collect::<Vec<_>>(), [(2, 1, "b"), (1, 2, "a")]);
        list.clear();
        note(&mut list, &mut last, "a", |a, b| a == b);
        assert_eq!((list[0].id, list[0].times), (3, 1));
    }

    #[test]
    fn records_are_few_short_and_recent() {
        let (mut list, mut last) = (Vec::new(), 0);
        for n in 0..MAX_RECORDS + 5 {
            note(&mut list, &mut last, n, |a, b| a == b);
        }
        assert!(list.len() == MAX_RECORDS && list[0].what == 5);
        list[0].at_ms = now_ms() - KEEP_MS - 1000;
        drop_old(&mut list);
        assert_eq!((list.len(), list[0].what), (MAX_RECORDS - 1, 6));
        assert!(short(&"\u{20ac}".repeat(5000)).chars().count() == 301 && short("x") == "x");
    }
}
