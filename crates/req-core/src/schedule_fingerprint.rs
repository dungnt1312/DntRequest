//! What a schedule approval covers: a SHA-256 over everything that shapes the sent request. A new
//! setting that changes what is sent, or where, must end up in here; secret values stay out (the
//! user may renew a token without approving again), except where one is part of the address.

use crate::folder_settings::Inherited;
use crate::host_certificates::HostCertificates;
use crate::http_request_resolve::resolve_with_boundary;
use crate::http_request_sender::ResolvedRequest;
use crate::environment_store::Environment;
use crate::item_path::ItemPath;
use crate::caller_policy::Caller;
use crate::oauth2_settings::{OAuthSettings, uses_access_token};
use crate::request_file_access::{FileRights, open_files};
use crate::request_model::RequestDoc;
use crate::request_payload::RequestPayload;
use crate::send_record_request::resolve_with_names;
use crate::workspace_store::Workspace;
use anyhow::Result;
use reqwest::Url;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::UNIX_EPOCH;

/// Stands for "cannot be sent as it is": once that changes, the job waits for the user again.
const UNSENDABLE: &[u8] = b"unsendable";

#[derive(Default)]
struct Fingerprint(Sha256);

impl Fingerprint {
    fn add(&mut self, part: &[u8]) {
        // With its length, so that text cannot move from one part to the next.
        self.0.update((part.len() as u64).to_le_bytes());
        self.0.update(part);
    }

    fn finish(self) -> String {
        self.0.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

/// The folder settings without the names of the folders, which may be renamed.
fn inherited_json(inherited: &Inherited) -> serde_json::Value {
    let mut settings = json!({
        "base_url": inherited.base_url.as_ref().map(|b| &b.value),
        "auth": inherited.auth.as_ref().map(|a| &a.value),
        "headers": inherited.headers.iter().map(|h| &h.value).collect::<Vec<_>>(),
        "variables": inherited.variables.iter().map(|v| &v.value).collect::<Vec<_>>(),
    });
    // Only when there are any, so that approvals from before there were hooks stay valid.
    if !inherited.hooks.is_empty() {
        settings["hooks"] = json!(inherited.hooks.iter().map(|h| &h.value).collect::<Vec<_>>());
    }
    settings
}

fn origin(url: &str) -> String {
    Url::parse(url).map(|url| url.origin().ascii_serialization()).unwrap_or_default()
}

/// Content of small files; size and time of the last change of large ones.
fn add_files(hash: &mut Fingerprint, body: &mut RequestPayload, ws: &Workspace, collection: &str) {
    let folder = ws.collection_dir(collection).ok();
    if open_files(ws, body, FileRights { caller: Caller::Schedule, collection: folder.as_deref() }).is_err() {
        hash.add(UNSENDABLE);
        return;
    }
    for file in body.files_mut().into_iter().filter_map(|file| file.opened.as_ref()) {
        match &file.small {
            Some(content) => hash.add(content),
            None => {
                let changed = std::fs::metadata(&file.path).and_then(|meta| meta.modified()).ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
                hash.add(format!("{} bytes, {:?}", file.len, changed.map(|at| at.as_nanos())).as_bytes());
            }
        }
    }
}

/// The request with visible variables filled in and secrets by name, so a changed variable counts.
fn add_request(hash: &mut Fingerprint, doc: &RequestDoc, scope: &Environment, real: &ResolvedRequest) -> Result<()> {
    let Ok(shown) = resolve_with_names(doc, scope, Some(real)) else {
        hash.add(UNSENDABLE);
        return Ok(());
    };
    hash.add(&serde_json::to_vec(&json!([shown.method, shown.url, shown.headers, shown.settings]))?);
    hash.add(shown.body.map(|body| body.shown_text()).unwrap_or_default().as_bytes());
    Ok(())
}

/// The fingerprint of a folder run: its requests in order, by their place inside the folder (the
/// collection itself may be renamed).
pub(crate) fn combined(target: &ItemPath, parts: &[(String, String)]) -> Result<String> {
    let mut hash = Fingerprint::default();
    for (path, fingerprint) in parts {
        hash.add(path.strip_prefix(target.as_str()).unwrap_or(path).as_bytes());
        hash.add(fingerprint.as_bytes());
    }
    Ok(hash.finish())
}

/// One request of a job.
pub(crate) struct JobRequest<'a> {
    pub collection: &'a str,
    /// The request file as read.
    pub file: &'a [u8],
    /// The panel or check.
    pub definition: &'a [u8],
    pub doc: &'a RequestDoc,
    pub inherited: &'a Inherited,
    pub environment: Option<&'a Environment>,
    /// Where the environment's OAuth 2 token comes from.
    pub oauth: Option<&'a OAuthSettings>,
}

pub(crate) fn fingerprint(ws: &Workspace, request: &JobRequest) -> Result<String> {
    let JobRequest { file, definition, doc, inherited, environment, oauth, .. } = *request;
    let mut hash = Fingerprint::default();
    hash.add(file);
    hash.add(definition);
    hash.add(&serde_json::to_vec(&inherited_json(inherited))?);
    let (doc, scope) = (inherited.apply(doc), inherited.scope(environment));
    // Added only where it matters, so approvals of other requests stay valid.
    if let Some(oauth) = oauth.filter(|_| uses_access_token(&doc)) {
        hash.add(&serde_json::to_vec(&oauth.shape())?);
    }
    // The boundary is random otherwise.
    match resolve_with_boundary(&doc, &scope.vars(), Some("fingerprint")) {
        Err(_) => hash.add(UNSENDABLE),
        Ok(mut real) => {
            hash.add(origin(&real.url).as_bytes());
            hash.add(real.proxy_url().map(origin).unwrap_or_default().as_bytes());
            if let Some(body) = &mut real.body {
                add_files(&mut hash, body, ws, request.collection);
            }
            add_request(&mut hash, &doc, &scope, &real)?;
            let certificates = HostCertificates::load(ws.data_dir())?;
            hash.add(&serde_json::to_vec(&certificates.choice_for(&real.url))?);
        }
    }
    Ok(hash.finish())
}

#[cfg(test)]
mod tests {
    use super::inherited_json;
    use crate::folder_settings::{FromFolder, Inherited};
    use crate::request_hooks::Hooks;

    /// The hash of this text is in the approvals of earlier versions.
    #[test]
    fn old_schedule_approvals_stay_valid() {
        let mut inherited = Inherited::default();
        assert_eq!(inherited_json(&inherited).to_string(), r#"{"base_url":null,"auth":null,"headers":[],"variables":[]}"#);
        inherited.hooks.push(FromFolder { value: Hooks { before: "a()".into(), after: String::new(), ..Default::default() }, folder: "shop".into() });
        assert_eq!(inherited_json(&inherited).to_string(), r#"{"base_url":null,"auth":null,"headers":[],"variables":[],"hooks":[{"before":"a()"}]}"#);
    }
}