//! Percent-encoding of query / form components, and splitting a typed URL into its base and a
//! params table (used by the sender and by both importers).

use crate::request_model::KeyValue;

/// Encodes everything except RFC 3986 unreserved characters (space becomes `%20`).
pub fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `key=value&...` of already substituted pairs.
pub fn encode_pairs(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", encode_component(k), encode_component(v))).collect::<Vec<_>>().join("&")
}

/// Reverse of form encoding (`+` is a space). `None` when the bytes are not UTF-8.
pub fn decode_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).filter(|h| bytes[i] == b'%' && h.iter().all(u8::is_ascii_hexdigit));
        match hex.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Decoded rows of a query string. `None` when some part cannot be decoded.
pub fn decode_pairs(query: &str) -> Option<Vec<KeyValue>> {
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            Some(KeyValue::new(decode_component(key)?, decode_component(value)?))
        })
        .collect()
}

/// Moves the query of `url` into params (the fragment, never sent, is dropped with it). A URL
/// whose query cannot be decoded is returned whole.
pub fn split_url_query(url: &str) -> (String, Vec<KeyValue>) {
    if let Some((base, query)) = url.split_once('?') {
        let query = query.split('#').next().unwrap_or_default();
        if let Some(params) = decode_pairs(query) {
            return (base.to_string(), params);
        }
    }
    (url.to_string(), Vec::new())
}
