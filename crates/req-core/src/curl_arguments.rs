//! The arguments of a cURL command for one request, before any shell quotes them. curl gives some
//! texts a meaning of its own (`@file`, `<file`, `;type=`, a leading `-`); here none of that can come
//! from the request, only from the file parts the user chose.

use crate::http_request_sender::ResolvedRequest;
use crate::request_payload::{BodyFileRef, PartContent, RequestPayload, WirePart};
use anyhow::{Result, ensure};
use regex::Regex;
use std::sync::LazyLock;

/// A type curl reads as a whole. Anything longer could go on with `;headers=@file`.
static PART_TYPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_!#$&^.+-]+/[A-Za-z0-9_!#$&^.+-]+(; ?charset=[A-Za-z0-9_.-]+)?$").expect("valid pattern"));

/// A header name, also with `{{name}}` in it. `-H @file` would read a file.
static HEADER_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_!#$%&'*+.^`|~{}-]+$").expect("valid pattern"));

pub(crate) struct CurlArguments {
    /// Flag and value; the URL has no flag.
    pub list: Vec<(&'static str, Option<String>)>,
    /// A text part has a content type, which `--form-string` cannot say.
    pub part_type_dropped: bool,
}

/// `-F 'name=@"path";type=...'`. In quotes a path may hold `,` and `;`.
fn file_part(part: &WirePart, file: &BodyFileRef) -> Result<String> {
    let path = file.path.replace('\\', "\\\\").replace('"', "\\\"");
    let kind = part.content_type.trim();
    ensure!(kind.is_empty() || PART_TYPE.is_match(kind), "cURL cannot be given the content type \"{kind}\" of the part {}", part.name.escape_debug());
    Ok(format!("{}=@\"{path}\"{}", part.name, if kind.is_empty() { String::new() } else { format!(";type={kind}") }))
}

/// `basic` = user name and password, given with `-u` instead of the header.
pub(crate) fn curl_arguments(req: &ResolvedRequest, basic: Option<&(String, String)>) -> Result<CurlArguments> {
    let mut list: Vec<(&'static str, Option<String>)> = Vec::new();
    let mut part_type_dropped = false;
    // `-X HEAD` would make curl wait for a body; a body would turn a bare GET into a POST.
    if req.method == "HEAD" && req.body.is_none() {
        list.push(("-I", None));
    } else if req.method != "GET" || req.body.is_some() {
        list.push(("-X", Some(req.method.clone())));
    }
    // Brackets and braces are patterns to curl.
    if req.url.contains(['[', ']', '{', '}']) {
        list.push(("-g", None));
    }
    list.push((if req.url.starts_with('-') { "--url" } else { "" }, Some(req.url.clone())));
    if let Some((username, password)) = basic {
        list.push(("-u", Some(format!("{username}:{password}"))));
    }
    let multipart = matches!(req.body, Some(RequestPayload::Multipart { .. }));
    for (name, value) in &req.headers {
        // curl writes its own multipart header, with its own boundary.
        if (multipart && name.eq_ignore_ascii_case("content-type")) || (basic.is_some() && name.eq_ignore_ascii_case("authorization")) {
            continue;
        }
        ensure!(HEADER_NAME.is_match(name), "\"{}\" is no header name", name.escape_debug());
        list.push(("-H", Some(if value.is_empty() { format!("{name};") } else { format!("{name}: {value}") })));
    }
    match &req.body {
        None => {}
        Some(RequestPayload::Bytes(body)) => list.push(("--data-raw", Some(String::from_utf8_lossy(body).into_owned()))),
        Some(RequestPayload::File(file)) => list.push(("--data-binary", Some(format!("@{}", file.path)))),
        Some(RequestPayload::Multipart { parts, .. }) => {
            for part in parts {
                // curl ends the name at the first `=`, and what follows could be `@file`.
                ensure!(!part.name.contains('='), "cURL cannot send a form part whose name has a \"=\": {}", part.name.escape_debug());
                match &part.content {
                    PartContent::Text(text) => {
                        part_type_dropped |= !part.content_type.is_empty();
                        list.push(("--form-string", Some(format!("{}={text}", part.name))));
                    }
                    PartContent::File(file) => list.push(("-F", Some(file_part(part, file)?))),
                }
            }
        }
    }
    if !req.settings.verify_tls {
        list.push(("--insecure", None));
    }
    ensure!(!list.iter().any(|(_, value)| value.as_ref().is_some_and(|v| v.contains('\0'))), "the request holds a NUL character, which no command line can carry");
    Ok(CurlArguments { list, part_type_dropped })
}
