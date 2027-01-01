//! Reads the words of a cURL command into the flags the importer cares about. Flags a request has
//! no place for are left out and named, except those about curl's own output; uploads from files
//! are refused.

use crate::request_model::{KeyValue, MultipartPart};
use crate::url_query_codec::encode_component;
use anyhow::{Result, anyhow, bail, ensure};

#[derive(Default)]
pub struct CurlArgs {
    pub method: Option<String>,
    /// Raw `-H` lines, plus the ones implied by `-b`, `-A`, `-e`.
    pub headers: Vec<String>,
    pub data: Vec<String>,
    /// The `--data-urlencode name=content` ones of `data`, before encoding.
    pub plain_fields: Vec<KeyValue>,
    pub json: Option<String>,
    pub form: Vec<MultipartPart>,
    pub user: Option<String>,
    pub url_flag: Option<String>,
    pub positionals: Vec<String>,
    pub get: bool,
    pub head: bool,
    pub follow_redirects: bool,
    pub insecure: bool,
    /// Flags without effect on the request, as written, each once.
    pub ignored: Vec<String>,
}

/// Short flags followed by a value, with their long name.
const SHORT_WITH_VALUE: &[(char, &str)] = &[
    ('X', "request"), ('H', "header"), ('d', "data"), ('u', "user"), ('b', "cookie"), ('A', "user-agent"), ('e', "referer"),
    ('F', "form"), ('T', "upload-file"), ('o', "output"), ('m', "max-time"), ('x', "proxy"), ('w', "write-out"),
    ('c', "cookie-jar"), ('E', "cert"), ('D', "dump-header"), ('U', "proxy-user"), ('K', "config"), ('r', "range"),
    ('C', "continue-at"), ('P', "ftp-port"), ('Q', "quote"), ('t', "telnet-option"), ('y', "speed-time"), ('Y', "speed-limit"), ('z', "time-cond"),
];

/// Long flags whose value is read and ignored (so it is not mistaken for the URL).
const IGNORED_WITH_VALUE: &[&str] = &[
    "output", "max-time", "connect-timeout", "proxy", "write-out", "cookie-jar", "cert", "key", "cacert", "dump-header",
    "proxy-user", "config", "range", "retry", "retry-delay", "max-redirs", "resolve", "limit-rate", "abstract-unix-socket", "alt-svc",
    "aws-sigv4", "capath", "cert-type", "ciphers", "connect-to", "continue-at", "crlfile", "curves", "delegation", "dns-interface",
    "dns-ipv4-addr", "dns-ipv6-addr", "dns-servers", "doh-url", "ech", "engine", "etag-compare", "etag-save", "expect100-timeout",
    "ftp-port", "happy-eyeballs-timeout-ms", "haproxy-clientip", "hsts", "interface", "ip-tos", "keepalive-cnt", "keepalive-time",
    "key-type", "libcurl", "local-port", "login-options", "max-filesize", "netrc-file", "noproxy", "oauth2-bearer", "output-dir",
    "parallel-max", "pass", "pinnedpubkey", "preproxy", "proto", "proto-default", "proto-redir", "proxy-cacert", "proxy-capath",
    "proxy-cert", "proxy-cert-type", "proxy-ciphers", "proxy-crlfile", "proxy-header", "proxy-key", "proxy-key-type", "proxy-pass",
    "proxy-pinnedpubkey", "proxy-service-name", "proxy-tls13-ciphers", "proxy1.0", "quote", "rate", "request-target",
    "retry-max-time", "sasl-authzid", "service-name", "socks4", "socks4a", "socks5", "socks5-gssapi-service", "socks5-hostname",
    "speed-limit", "speed-time", "stderr", "telnet-option", "time-cond", "tls-max", "tls13-ciphers", "tlsauthtype", "tlspassword",
    "tlsuser", "trace", "trace-ascii", "trace-config", "unix-socket", "url-query", "variable", "vlan-priority",
];

/// Only about what curl prints or how it exits, so not worth a word to the user.
const QUIET: &[&str] = &[
    "silent", "show-error", "verbose", "include", "show-headers", "fail", "fail-with-body", "globoff", "no-buffer", "progress-bar", "no-progress-meter", "compressed",
];
const QUIET_SHORT: &str = "sSvifgN#";

/// Words that end the command: what follows belongs to another request or program.
const ENDS: &[&str] = &["--next", "-:", "|", "||", "&&", "&", ";", ">", ">>", "2>", "curl", "curl.exe"];

const LONG_WITH_VALUE: &[&str] = &[
    "request", "header", "data", "data-raw", "data-binary", "data-ascii", "data-urlencode", "json", "user", "url", "cookie",
    "user-agent", "referer", "form", "form-string", "upload-file",
];

impl CurlArgs {
    pub fn read(words: &[String]) -> Result<Self> {
        let mut args = Self::default();
        let mut words = words.iter();
        while let Some(word) = words.next() {
            if ENDS.contains(&word.as_str()) {
                args.ignore(&format!("everything after {word}"));
                break;
            }
            let mut next_value = |flag: &str| words.next().cloned().ok_or_else(|| anyhow!("flag {flag} is missing its value"));
            if let Some(name) = word.strip_prefix("--") {
                if LONG_WITH_VALUE.contains(&name) || IGNORED_WITH_VALUE.contains(&name) {
                    let value = next_value(word)?;
                    args.apply(name, word, value)?;
                } else {
                    match name {
                        "get" => args.get = true,
                        "head" => args.head = true,
                        "location" => args.follow_redirects = true,
                        "insecure" => args.insecure = true,
                        name if QUIET.contains(&name) => {}
                        _ => args.ignore(word),
                    }
                }
            } else if let Some(cluster) = word.strip_prefix('-').filter(|c| !c.is_empty()) {
                // `-sSL`, `-XPOST`, `-H'A: b'`.
                for (i, flag) in cluster.char_indices() {
                    if let Some((_, name)) = SHORT_WITH_VALUE.iter().find(|(short, _)| *short == flag) {
                        let attached = &cluster[i + flag.len_utf8()..];
                        let value = if attached.is_empty() { next_value(word)? } else { attached.to_string() };
                        args.apply(name, &format!("-{flag}"), value)?;
                        break;
                    }
                    match flag {
                        'G' => args.get = true,
                        'I' => args.head = true,
                        'L' => args.follow_redirects = true,
                        'k' => args.insecure = true,
                        flag if QUIET_SHORT.contains(flag) => {}
                        _ => args.ignore(&format!("-{flag}")),
                    }
                }
            } else {
                args.positionals.push(word.clone());
            }
        }
        Ok(args)
    }

    fn ignore(&mut self, flag: &str) {
        if !self.ignored.iter().any(|known| known == flag) {
            self.ignored.push(flag.to_string());
        }
    }

    /// `written` is the flag as it stands in the command.
    fn apply(&mut self, name: &str, written: &str, value: String) -> Result<()> {
        match name {
            "request" => self.method = Some(value),
            "header" if value.starts_with('@') => self.ignore(&format!("{written} @file")),
            "header" => self.headers.push(value),
            "data" | "data-binary" | "data-ascii" => {
                ensure!(!value.starts_with('@'), "reading the body from a file is not supported yet: {value}");
                self.data.push(value);
            }
            "data-raw" => self.data.push(value),
            "data-urlencode" => {
                self.data.push(urlencode_data(&value)?);
                if let Some((name, content)) = value.split_once('=').filter(|(name, _)| !name.is_empty() && !name.contains(['%', '+', '&'])) {
                    self.plain_fields.push(KeyValue::new(name, content));
                }
            }
            "json" => {
                ensure!(!value.starts_with('@'), "reading the body from a file is not supported yet: {value}");
                self.json.get_or_insert_default().push_str(&value);
            }
            "user" => self.user = Some(value),
            "url" => self.url_flag = Some(value),
            // Without `=` curl reads it as a cookie file, which is not imported.
            "cookie" if value.contains('=') => self.headers.push(format!("Cookie: {value}")),
            "user-agent" => self.headers.push(format!("User-Agent: {value}")),
            "referer" => self.headers.push(format!("Referer: {value}")),
            "form" | "form-string" => self.form.push(form_part(written, &value, name == "form")?),
            "upload-file" => bail!("sending a file is not supported in an import: {written} {value}"),
            _ => self.ignore(written),
        }
        Ok(())
    }
}

/// `name=content`, with `;type=…` after the content when `special` (`-F`, not `--form-string`).
fn form_part(written: &str, value: &str, special: bool) -> Result<MultipartPart> {
    let (name, content) = value.split_once('=').ok_or_else(|| anyhow!("{written} needs name=content: {value}"))?;
    if !special {
        return Ok(MultipartPart::text(name, content));
    }
    ensure!(!content.starts_with(['@', '<']), "sending a file is not supported in an import: {written} {value}");
    let (content, content_type) = content.rsplit_once(";type=").unwrap_or((content, ""));
    Ok(MultipartPart { content_type: content_type.trim().into(), ..MultipartPart::text(name, content) })
}

/// `--data-urlencode`: `content`, `=content` or `name=content`.
fn urlencode_data(value: &str) -> Result<String> {
    // As in curl: `@` names a file only when no `=` stands in the value.
    ensure!(value.contains('=') || !value.contains('@'), "reading the body from a file is not supported yet: {value}");
    let (name, content) = value.split_once('=').unwrap_or(("", value));
    let encoded = encode_component(content);
    Ok(if name.is_empty() { encoded } else { format!("{name}={encoded}") })
}
