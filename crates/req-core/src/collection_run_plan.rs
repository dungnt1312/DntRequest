//! What a collection run sends, read once at its start: the requests of a folder in tree order, each
//! with what it inherits. What is planned (and approved) is what is sent.

use crate::api_tool_item_guard::ensure_item_path;
use crate::approved_run_request::ApprovedContent;
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::workspace_store::Workspace;
use anyhow::{Result, ensure};
use std::collections::BTreeSet;

#[derive(Clone)]
pub struct PlannedRequest {
    pub path: ItemPath,
    pub doc: RequestDoc,
    pub(crate) inherited: Inherited,
    /// `None` = the plan is no approved job.
    pub(crate) approved: Option<ApprovedContent>,
}

/// How to run a plan.
#[derive(Clone, Debug, PartialEq)]
pub struct RunOptions {
    pub environment: Option<String>,
    pub iterations: u32,
    pub delay_ms: u64,
    pub stop_on_failure: bool,
    /// Off = the run starts with a copy of the environment's cookies and keeps its own changes.
    pub use_environment_cookies: bool,
    /// Paths to send, also ones marked "Skip in runs". `None` = all that are not marked.
    pub only: Option<BTreeSet<String>>,
    /// A capture that would replace a secret from before the run is left out, with a warning.
    pub keep_existing_secrets: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self { environment: None, iterations: 1, delay_ms: 0, stop_on_failure: false, use_environment_cookies: false, only: None, keep_existing_secrets: false }
    }
}

pub const MAX_ITERATIONS: u32 = 1000;
pub const MAX_DELAY_MS: u64 = 60_000;

impl RunOptions {
    pub fn selects(&self, planned: &PlannedRequest) -> bool {
        match &self.only {
            Some(only) => only.contains(planned.path.as_str()),
            None => !planned.doc.run.skip,
        }
    }
}

/// The requests of the folder (or collection) `target` in tree order, or the one request of that name.
pub fn plan_run(definitions: &Workspace, target: &ItemPath) -> Result<Vec<PlannedRequest>> {
    ensure_item_path(target)?;
    let paths = if definitions.folder(target)?.is_dir() {
        definitions.request_paths_in(target)?
    } else {
        ensure!(definitions.request_file(target)?.is_file(), "request or folder not found: {target}");
        vec![target.clone()]
    };
    paths
        .into_iter()
        .map(|path| Ok(PlannedRequest { doc: definitions.read_request(&path)?, inherited: Inherited::of_request(definitions, &path)?, approved: None, path }))
        .collect()
}
