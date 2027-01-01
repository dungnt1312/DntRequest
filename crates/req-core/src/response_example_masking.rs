//! What a response example may keep. Declared secrets, captured and command values and cookies come from the vault
//! (`SecretSet`); credentials that nobody declared are found by the name of their field or header, as in an import. An
//! example is masked when it is written and again when it is read: the file may have been edited.

use crate::postman_variables_import::ImportedSecrets;
use crate::request_model::{KeyValue, RequestDoc};
use crate::response_credential_headers::{is_hidden_header, redact_credentials};
use crate::response_examples_store::ResponseExample;
use crate::secret_mask::SecretSet;
use crate::send_record::MAX_RECORD_BODY_BYTES;
use anyhow::{Context, Result};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// A number replaced by its name needs quotes, or the body is no JSON any more.
static BARE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(":\s*)(\{\{[\w.-]+\}\})"#).expect("valid pattern"));

pub(crate) fn mask_json(value: &mut Value, mask: &SecretSet) {
    match value {
        Value::String(text) => *text = mask.mask(text),
        Value::Array(list) => list.iter_mut().for_each(|v| mask_json(v, mask)),
        Value::Object(map) => map.values_mut().for_each(|v| mask_json(v, mask)),
        _ => {}
    }
}

/// The values of the headers that records never show, by the name of the cookie or header.
fn add_header_credentials(found: &mut SecretSet, headers: &[(String, String)]) {
    for (name, value) in headers.iter().filter(|(name, _)| is_hidden_header(name)) {
        if name.trim().to_ascii_lowercase().starts_with("set-cookie") {
            if let Some((cookie, value)) = value.split(';').next().unwrap_or_default().split_once('=') {
                found.add_cookie(&format!("cookie:{}", cookie.trim()), value.trim());
            }
        } else {
            // `Bearer abc`: the body may repeat it without the word in front.
            found.add(&name.trim().to_ascii_lowercase(), value.split_once(' ').map_or(value.as_str(), |(_, credential)| credential).trim());
        }
    }
}

fn masked_request(doc: &RequestDoc, known: &SecretSet, sealed: &mut ImportedSecrets) -> Result<RequestDoc> {
    // Scripts are no part of an example, and an imported one is for the user only.
    let mut doc = RequestDoc { hooks: Default::default(), skip_inherited: Vec::new(), ..doc.clone() };
    let mut json = serde_json::to_value(&doc)?;
    mask_json(&mut json, known);
    doc = serde_json::from_value(json).context("couldn't mask the request")?;
    sealed.seal_request(&mut doc);
    Ok(doc)
}

/// `known`: the secrets of the workspace.
pub(crate) fn masked_example(mut example: ResponseExample, known: &SecretSet) -> Result<ResponseExample> {
    // Never stored: only their names are used.
    let mut sealed = ImportedSecrets::default();
    example.request = masked_request(&example.request, known, &mut sealed)?;
    let response = &mut example.response;
    let mut rows: Vec<KeyValue> = redact_credentials(&response.headers).into_iter().map(|(name, value)| KeyValue::new(name, known.mask(&value))).collect();
    // The others are hidden already.
    rows.iter_mut().filter(|row| !is_hidden_header(&row.key)).for_each(|row| sealed.seal_rows(std::slice::from_mut(row)));
    let body = response.body.take().map(|body| {
        // With room for what gets shorter; the end is cut below.
        let (body, cut) = known.mask_capped(&body, MAX_RECORD_BODY_BYTES * 4);
        response.truncated |= cut;
        sealed.seal_text(&body, |text| BARE_NAME.replace_all(&text, "$1\"$2\"").into_owned())
    });
    let mut all = known.clone();
    sealed.0.iter().for_each(|found| all.add(&found.key, &found.value));
    add_header_credentials(&mut all, &response.headers);
    response.headers = rows.into_iter().map(|row| (all.mask(&row.key), all.mask(&row.value))).collect();
    response.status_text = all.mask(&response.status_text);
    if let Some(body) = body {
        let (body, cut) = all.mask_capped(&body, MAX_RECORD_BODY_BYTES);
        response.truncated |= cut;
        response.body = Some(body);
    }
    example.note = all.mask(&example.note);
    let mut request = serde_json::to_value(&example.request)?;
    mask_json(&mut request, &all);
    example.request = serde_json::from_value(request).context("couldn't mask the request")?;
    Ok(example)
}
