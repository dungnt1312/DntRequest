//! Snippets that are not a programming language: cURL for PowerShell, and the HTTP message itself.

use crate::code_snippet::SnippetRequest;
use crate::code_snippet_text::powershell_argument;
use crate::curl_arguments::CurlArguments;
use crate::request_payload::RequestPayload;
use anyhow::{Result, ensure};

/// Runs in Windows PowerShell 5.1 and in PowerShell 7: the setting makes 7 pass quotes as 5.1 does.
pub(crate) fn curl_powershell(arguments: &CurlArguments) -> String {
    let parts: Vec<String> = arguments
        .list
        .iter()
        .map(|(flag, value)| match value {
            None => flag.to_string(),
            Some(value) if flag.is_empty() => powershell_argument(value),
            Some(value) => format!("{flag} {}", powershell_argument(value)),
        })
        .collect();
    format!("& {{\n  $PSNativeCommandArgumentPassing = 'Legacy'\n  curl.exe {}\n}}", parts.join(" `\n    "))
}

/// The message as HTTP/1.1. A file is shown by name. Nothing can be quoted in its head, so a line break
/// there would start a header of its own.
pub(crate) fn http_message(snippet: &SnippetRequest) -> Result<String> {
    let request = &snippet.request;
    // Split as text: with `{{names}}` in it the address need not be a valid URL.
    let rest = request.url.split_once("://").map_or(request.url.as_str(), |(_, rest)| rest);
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut lines = vec![format!("{} {slash}{path} HTTP/1.1", request.method)];
    if !snippet.headers().any(|(name, _)| name.eq_ignore_ascii_case("host")) {
        lines.push(format!("Host: {}", host.rsplit('@').next().unwrap_or(host)));
    }
    if let Some((username, password)) = &snippet.basic {
        lines.push(format!("Authorization: Basic <Base64 of {username}:{password}>"));
    }
    // Here the boundary belongs to the message.
    let boundary = request.headers.iter().filter(|(name, _)| matches!(request.body, Some(RequestPayload::Multipart { .. })) && name.eq_ignore_ascii_case("content-type"));
    lines.extend(snippet.headers().chain(boundary.map(|(k, v)| (k.as_str(), v.as_str()))).map(|(name, value)| format!("{name}: {value}")));
    ensure!(!lines.iter().any(|line| line.chars().any(|c| c.is_control() && c != '\t')), "a header, the user name or the password holds a line break or another control character, which would change the HTTP message");
    let body = request.body.as_ref().map(RequestPayload::shown_text).unwrap_or_default();
    let known_size = matches!(request.body, Some(RequestPayload::Bytes(_))) && !body.contains("{{");
    if known_size {
        lines.push(format!("Content-Length: {}", body.len()));
    }
    Ok(format!("{}\n\n{}", lines.join("\n"), body.replace("\r\n", "\n")))
}
