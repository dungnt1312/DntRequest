//! Every spelling under which a secret value can show up in a URL, header, body or response.

use crate::url_query_codec::encode_component;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use reqwest::Url;

pub(crate) fn base64_forms(bytes: &[u8]) -> [String; 4] {
    [STANDARD.encode(bytes), STANDARD_NO_PAD.encode(bytes), URL_SAFE.encode(bytes), URL_SAFE_NO_PAD.encode(bytes)]
}

/// Lower and upper case.
pub(crate) fn hex_forms(bytes: &[u8]) -> [String; 2] {
    [bytes.iter().map(|byte| format!("{byte:02x}")).collect(), bytes.iter().map(|byte| format!("{byte:02X}")).collect()]
}

/// Shortest Base64 piece worth searching for: a shorter one turns up in any binary data.
const MIN_BASE64_PIECE: usize = 6;

/// The Base64 characters that depend on `bytes` alone, for each way they can lie in a longer
/// encoded text (`user:secret`, a file holding the secret, ...).
pub(crate) fn base64_pieces(bytes: &[u8]) -> Vec<String> {
    let mut pieces = Vec::new();
    for offset in 0..3 {
        let padded = [&[0u8; 3][..offset], bytes].concat();
        let (first, end) = ((offset * 8).div_ceil(6), padded.len() * 8 / 6);
        for encoded in [STANDARD_NO_PAD.encode(&padded), URL_SAFE_NO_PAD.encode(&padded)] {
            pieces.push(encoded[first..end].to_string());
        }
    }
    pieces.retain(|piece| piece.len() >= MIN_BASE64_PIECE);
    pieces
}

/// `%2F` -> `%2f`, leaving the rest of the text alone.
fn lower_escapes(encoded: &str) -> String {
    let mut out = String::with_capacity(encoded.len());
    let mut hex = 0u8;
    for c in encoded.chars() {
        out.push(if hex > 0 { c.to_ascii_lowercase() } else { c });
        hex = if c == '%' { 2 } else { hex.saturating_sub(1) };
    }
    out
}

/// How the URL parser (the one that builds the request) rewrites the value in each position.
fn url_forms(value: &str, forms: &mut Vec<String>) {
    let Ok(base) = Url::parse("http://host.invalid/") else { return };
    let mut url = base.clone();
    url.set_path(value);
    forms.push(url.path().trim_start_matches('/').to_string());
    let mut url = base.clone();
    url.set_query(Some(value));
    forms.extend(url.query().map(String::from));
    let mut url = base;
    if url.set_password(Some(value)).is_ok() {
        forms.extend(url.password().map(String::from));
    }
    // A secret that is itself an address: the host is lower-cased, default port dropped.
    if let Ok(url) = Url::parse(value)
        && url.has_host()
    {
        forms.push(url.as_str().trim_end_matches('/').to_string());
    }
    // As (part of) a host name: percent-decoded, lower-cased, punycode.
    if let Ok(url) = Url::parse(&format!("http://{value}.invalid/"))
        && let Some(host) = url.host_str().and_then(|h| h.strip_suffix(".invalid"))
    {
        forms.push(host.to_string());
    }
    forms.push(value.to_lowercase());
}

pub(crate) fn secret_forms(value: &str) -> Vec<String> {
    let encoded = encode_component(value);
    let mut forms = vec![value.to_string(), lower_escapes(&encoded), encoded.replace("%20", "+"), encoded];
    url_forms(value, &mut forms);
    // As quoted inside a JSON string.
    if let Ok(quoted) = serde_json::to_string(value) {
        forms.push(quoted[1..quoted.len() - 1].to_string());
    }
    forms.extend(base64_forms(value.as_bytes()));
    forms.extend(hex_forms(value.as_bytes()));
    forms
}
