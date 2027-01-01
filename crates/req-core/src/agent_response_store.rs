//! The last answers of the sends of agents, so that an agent can read on where `send_request` had to cut
//! (`read_response_body`). In memory only, per project and kind of caller, and only as text in which every secret is
//! `{{name}}` already. A withheld answer is kept as the note that stands in its place.

use crate::caller_policy::Caller;
use crate::workspace_store::Workspace;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Per project; the oldest one goes.
pub(crate) const KEPT_RESPONSES: usize = 20;
/// Text of one project. The newest answer is kept whatever its size.
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct KeptResponse {
    id: String,
    /// The chat and MCP agents may send with different environments, so neither reads what the other got.
    caller: Caller,
    /// Masked as a whole.
    pub body: String,
    /// The answer went on after `body`.
    pub incomplete: bool,
}

#[derive(Default)]
struct State {
    made: u64,
    projects: BTreeMap<PathBuf, VecDeque<KeptResponse>>,
}

static STATE: Mutex<State> = Mutex::new(State { made: 0, projects: BTreeMap::new() });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Returns the id to read it with. `body` is masked.
pub(crate) fn keep_response(ws: &Workspace, caller: Caller, body: String, incomplete: bool) -> String {
    let mut state = state();
    state.made += 1;
    let id = format!("response-{}", state.made);
    let kept = state.projects.entry(ws.root().to_path_buf()).or_default();
    kept.push_back(KeptResponse { id: id.clone(), caller, body, incomplete });
    while kept.len() > KEPT_RESPONSES || (kept.len() > 1 && kept.iter().map(|one| one.body.len()).sum::<usize>() > MAX_BYTES) {
        kept.pop_front();
    }
    id
}

pub(crate) fn find_response(ws: &Workspace, caller: Caller, id: &str) -> Option<KeptResponse> {
    state().projects.get(ws.root())?.iter().find(|one| one.id == id && one.caller == caller).cloned()
}

#[cfg(test)]
mod tests {
    use super::{KEPT_RESPONSES, MAX_BYTES, find_response, keep_response};
    use crate::caller_policy::Caller;
    use crate::workspace_store::Workspace;

    #[test]
    fn a_project_keeps_its_last_answers_only() {
        let dir = std::env::temp_dir().join(format!("req-responses-{}", std::process::id()));
        let [shop, billing] = ["shop", "billing"].map(|name| Workspace::open(dir.join(name)).unwrap());
        let ids: Vec<String> = (0..KEPT_RESPONSES + 1).map(|n| keep_response(&shop, Caller::Mcp, format!("body {n}"), false)).collect();
        assert!(find_response(&shop, Caller::Mcp, &ids[0]).is_none());
        assert_eq!(find_response(&shop, Caller::Mcp, &ids[1]).unwrap().body, "body 1");
        // Neither another project nor the other kind of agent gets it.
        assert!(find_response(&billing, Caller::Mcp, &ids[1]).is_none() && find_response(&shop, Caller::Chat, &ids[1]).is_none());
        let big = keep_response(&shop, Caller::Mcp, "x".repeat(MAX_BYTES + 1), true);
        assert!(find_response(&shop, Caller::Mcp, &big).is_some() && find_response(&shop, Caller::Mcp, &ids[KEPT_RESPONSES]).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
