//! Environments that got another name or were deleted by somebody other than the panel that shows them: an open panel
//! goes on with the new name, or without an environment, as it does after the user's own click. The UI polls this.

use crate::workspace_store::Workspace;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// More than nobody collects would only grow.
const MAX_KEPT: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentMove {
    /// The workspace folder.
    pub root: PathBuf,
    pub collection: String,
    pub from: String,
    /// `None` = deleted.
    pub to: Option<String>,
}

static MOVES: Mutex<Vec<EnvironmentMove>> = Mutex::new(Vec::new());

/// Those not shown yet, in the order they happened.
pub fn take_environment_moves() -> Vec<EnvironmentMove> {
    std::mem::take(&mut MOVES.lock().unwrap_or_else(PoisonError::into_inner))
}

pub(crate) fn note_environment_move(ws: &Workspace, collection: &str, from: &str, to: Option<&str>) {
    let mut moves = MOVES.lock().unwrap_or_else(PoisonError::into_inner);
    moves.push(EnvironmentMove { root: ws.root().to_path_buf(), collection: collection.to_string(), from: from.to_string(), to: to.map(String::from) });
    let surplus = moves.len().saturating_sub(MAX_KEPT);
    moves.drain(..surplus);
}
