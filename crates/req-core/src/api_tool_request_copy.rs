//! `copy_from` of `save_request`: a new request that starts as a copy of another one. The copy is what an agent would have
//! written after reading the source: secrets by their names, and nothing that only the user may switch.

use crate::api_tool_folder_settings::mask_texts;
use crate::api_tool_item_guard::ensure_item_path;
use crate::api_tool_registry::{ToolContext, optional_str};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::item_path::ItemPath;
use crate::request_file_access::is_workspace_relative;
use crate::request_model::{PartKind, RequestBody, RequestDoc};
use crate::request_settings::ProxySetting;
use anyhow::{Context, Result, ensure};

pub(crate) const COPY_HELP: &str = "Path of a request to copy, for a new request only; `request` is then optional. Not copied: response examples, an imported script, a certificate check that is off, a named proxy, a file outside the workspace, and which inherited hooks are skipped (`not_copied` names them). Its hooks may wait for the user's review again; the result says so";

pub(crate) fn source_of(args: &serde_json::Value) -> Result<Option<ItemPath>> {
    let source = optional_str(args, "copy_from")?.filter(|text| !text.trim().is_empty()).map(ItemPath::parse).transpose()?;
    source.iter().try_for_each(ensure_item_path)?;
    Ok(source)
}

/// A file outside the workspace was picked by the user, for the source.
fn drop_picked_files(body: &mut RequestBody) -> bool {
    let picked = |path: &str| !path.is_empty() && !is_workspace_relative(path);
    let paths: Vec<&mut String> = match body {
        RequestBody::Multipart { parts } => parts.iter_mut().filter(|part| part.kind == PartKind::File).map(|part| &mut part.value).collect(),
        RequestBody::Binary { path, .. } => vec![path],
        _ => Vec::new(),
    };
    let mut dropped = false;
    for path in paths.into_iter().filter(|path| picked(path)) {
        path.clear();
        dropped = true;
    }
    dropped
}

/// What a copy of the request at `source` starts with, and what of it was left behind.
pub(crate) fn copied_request(ctx: &ToolContext, source: &ItemPath) -> Result<(RequestDoc, Vec<&'static str>)> {
    let doc = ctx.workspace.read_request(source).with_context(|| format!("there is no request to copy at {source}"))?;
    let mut json = serde_json::to_value(&doc)?;
    mask_texts(&mut json, &workspace_secrets(ctx.real_workspace())?);
    let mut copy: RequestDoc = serde_json::from_value(json).with_context(|| format!("couldn't copy {source}"))?;
    let mut left_out = Vec::new();
    if !std::mem::replace(&mut copy.settings.verify_tls, true) {
        left_out.push("that the certificate is not checked");
    }
    if matches!(copy.settings.proxy, ProxySetting::Url { .. }) {
        copy.settings.proxy = ProxySetting::System;
        left_out.push("the proxy");
    }
    if drop_picked_files(&mut copy.body) {
        left_out.push("the file outside the workspace");
    }
    if !std::mem::take(&mut copy.hooks.imported).is_empty() {
        left_out.push("the imported script");
    }
    if !std::mem::take(&mut copy.skip_inherited).is_empty() {
        left_out.push("which inherited hooks it skips");
    }
    Ok((copy, left_out))
}

/// A copy never replaces something.
pub(crate) fn ensure_new(path: &ItemPath, created: bool) -> Result<()> {
    ensure!(created, "{path} exists already; \"copy_from\" only makes a new request");
    Ok(())
}
