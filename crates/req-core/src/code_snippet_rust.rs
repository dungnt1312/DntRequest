//! Rust with `reqwest::blocking`.

use crate::code_snippet::SnippetRequest;
use crate::code_snippet_text::rust as text_of;
use crate::request_payload::{PartContent, RequestPayload};

pub(crate) fn reqwest_blocking(snippet: &SnippetRequest) -> String {
    let request = &snippet.request;
    let mut features = vec!["\"blocking\""];
    let mut before = Vec::new();
    let mut client = "reqwest::blocking::Client::builder()".to_string();
    if !request.settings.verify_tls {
        client.push_str(".danger_accept_invalid_certs(true)");
    }
    if !request.settings.follow_redirects {
        client.push_str(".redirect(reqwest::redirect::Policy::none())");
    }
    before.push(format!("    let client = {client}.build()?;"));
    let plain = ["GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS", "CONNECT", "PATCH", "TRACE"].contains(&request.method.as_str());
    let method = if plain { format!("reqwest::Method::{}", request.method) } else { format!("reqwest::Method::from_bytes(b{:?})?", request.method) };
    let mut calls = vec![format!("        .request({method}, {})", text_of(&request.url))];
    calls.extend(snippet.headers().map(|(name, value)| format!("        .header({}, {})", text_of(name), text_of(value))));
    if let Some((username, password)) = &snippet.basic {
        calls.push(format!("        .basic_auth({}, Some({}))", text_of(username), text_of(password)));
    }
    match &request.body {
        None => {}
        Some(RequestPayload::Bytes(bytes)) => calls.push(format!("        .body({})", text_of(&String::from_utf8_lossy(bytes)))),
        Some(RequestPayload::File(file)) => calls.push(format!("        .body(std::fs::File::open({})?)", text_of(&file.path))),
        Some(RequestPayload::Multipart { parts, .. }) => {
            features.push("\"multipart\"");
            before.push("    use reqwest::blocking::multipart::{Form, Part};".into());
            let rows = parts.iter().map(|part| {
                let kind = if part.content_type.is_empty() { String::new() } else { format!(".mime_str({})?", text_of(&part.content_type)) };
                match &part.content {
                    PartContent::Text(text) if kind.is_empty() => format!("\n        .text({}, {})", text_of(&part.name), text_of(text)),
                    PartContent::Text(text) => format!("\n        .part({}, Part::text({}){kind})", text_of(&part.name), text_of(text)),
                    PartContent::File(file) => format!("\n        .part({}, Part::file({})?{kind})", text_of(&part.name), text_of(&file.path)),
                }
            });
            before.push(format!("    let form = Form::new(){};", rows.collect::<String>()));
            calls.push("        .multipart(form)".into());
        }
    }
    format!(
        "// Cargo.toml: reqwest = {{ version = \"0.12\", features = [{}] }}\nfn main() -> Result<(), Box<dyn std::error::Error>> {{\n{}\n    let response = client\n{}\n        .send()?;\n    println!(\"{{}} {{}}\", response.status(), response.text()?);\n    Ok(())\n}}",
        features.join(", "),
        before.join("\n"),
        calls.join("\n"),
    )
}
