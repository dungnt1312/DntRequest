//! One request of a job, read and hashed together: what the approval covers is what is sent. A hook may send it once more
//! later in the run, so it can be compared with the files again (`is_as_approved`).

use crate::collection_run_plan::PlannedRequest;
use crate::environment_store::Environment;
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::oauth2_settings::OAuthSettings;
use crate::request_model::RequestDoc;
use crate::schedule_fingerprint::{JobRequest, fingerprint};
use crate::send_gateway_types::SendContext;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};

/// What the approval says about one request.
#[derive(Clone)]
pub(crate) struct ApprovedContent {
    /// See `JobRequest::definition`.
    definition: Vec<u8>,
    /// See `schedule_fingerprint`.
    pub fingerprint: String,
}

/// OAuth 2 settings of the job's environment.
pub(crate) fn oauth_of(ws: &Workspace, collection: &str, environment: Option<&str>) -> Result<Option<OAuthSettings>> {
    environment.map(|name| anyhow::Ok(TrustedCollection::open(ws, collection)?.oauth(name))).transpose()
}

pub(crate) fn read_with_fingerprint(ws: &Workspace, path: &ItemPath, definition: &[u8], environment: Option<&Environment>, oauth: Option<&OAuthSettings>) -> Result<(PlannedRequest, String)> {
    let context = || format!("couldn't read request {path}");
    let file = std::fs::read(ws.request_file(path)?).with_context(context)?;
    let doc: RequestDoc = serde_json::from_slice(file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&file)).with_context(context)?;
    let inherited = Inherited::of_request(ws, path)?;
    let request = JobRequest { collection: path.collection(), file: &file, definition, doc: &doc, inherited: &inherited, environment, oauth };
    let fingerprint = fingerprint(ws, &request)?;
    let approved = Some(ApprovedContent { definition: definition.to_vec(), fingerprint: fingerprint.clone() });
    Ok((PlannedRequest { path: path.clone(), doc, inherited, approved }, fingerprint))
}

impl PlannedRequest {
    /// Whether everything the approval covers is still the same: file, folder settings, content of its files, destination,
    /// certificates. One nobody approved is not.
    pub(crate) fn is_as_approved(&self, ctx: &SendContext, environment: Option<&str>) -> bool {
        let Some(approved) = &self.approved else { return false };
        let now = oauth_of(&ctx.workspace, self.path.collection(), environment)
            .and_then(|oauth| read_with_fingerprint(&ctx.workspace, &self.path, &approved.definition, ctx.checked_environment.as_ref(), oauth.as_ref()));
        now.is_ok_and(|(_, fingerprint)| fingerprint == approved.fingerprint)
    }
}
