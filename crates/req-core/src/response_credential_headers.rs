//! Credentials a server makes up (session cookies, fresh tokens) are not declared secrets, yet
//! they are what the secret buys. Their values are hidden in every record, so agents, the AI
//! provider, the log and saved examples see that the header is there but not what it says.
//! Tokens inside response bodies are not recognised.

pub(crate) const REDACTED: &str = "<redacted>";

/// Whole value hidden. Names in lower case; `x-...-token` headers are matched by shape.
const CREDENTIAL_HEADERS: [&str; 6] = ["authorization", "proxy-authorization", "authentication-info", "proxy-authentication-info", "x-api-key", "x-session-id"];

fn is_credential(name: &str) -> bool {
    CREDENTIAL_HEADERS.contains(&name) || (name.starts_with("x-") && name.ends_with("-token"))
}

/// Whether records show this header without its value.
pub(crate) fn is_hidden_header(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    matches!(name.as_str(), "set-cookie" | "set-cookie2") || is_credential(&name)
}

/// One header value as records show it.
pub(crate) fn redact_credential(name: &str, value: &str) -> String {
    redact_credentials(&[(name.trim().to_string(), value.to_string())]).pop().map(|(_, value)| value).unwrap_or_default()
}

/// `sid=<redacted>; Path=/`: the cookie's name and attributes stay.
fn cookie(value: &str) -> String {
    let (pair, attributes) = value.split_once(';').map_or((value, String::new()), |(pair, rest)| (pair, format!(";{rest}")));
    let name = pair.split_once('=').map_or("cookie", |(name, _)| name);
    format!("{name}={REDACTED}{attributes}")
}

pub(crate) fn redact_credentials(headers: &[(String, String)]) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            let shown = match name.to_ascii_lowercase().as_str() {
                "set-cookie" | "set-cookie2" => cookie(value),
                // The scheme says how to log in. Basic and Bearer challenges only add a realm and an
                // error text, which help; the others carry nonces and tokens.
                "www-authenticate" | "proxy-authenticate" => match value.trim().split_once(' ') {
                    Some((scheme, _)) if name.eq_ignore_ascii_case("proxy-authenticate") || !["basic", "bearer"].contains(&scheme.to_ascii_lowercase().as_str()) => format!("{scheme} {REDACTED}"),
                    _ => value.clone(),
                },
                lower if is_credential(lower) => REDACTED.to_string(),
                _ => value.clone(),
            };
            (name.clone(), shown)
        })
        .collect()
}
