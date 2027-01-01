//! Python with the `requests` package.

use crate::code_snippet::SnippetRequest;
use crate::code_snippet_text::{python, quoted};
use crate::request_payload::{PartContent, RequestPayload};

pub(crate) fn requests(snippet: &SnippetRequest) -> String {
    let request = &snippet.request;
    let mut arguments = vec![format!("    {},", quoted(&request.method)), format!("    {},", quoted(&request.url))];
    let headers: Vec<String> = snippet.headers().map(|(name, value)| format!("        {}: {},", quoted(name), quoted(value))).collect();
    if !headers.is_empty() {
        arguments.push(format!("    headers={{\n{}\n    }},", headers.join("\n")));
    }
    if let Some((username, password)) = &snippet.basic {
        arguments.push(format!("    auth=({}, {}),", quoted(username), quoted(password)));
    }
    match &request.body {
        None => {}
        // Bytes: `requests` would send a str as Latin-1.
        Some(RequestPayload::Bytes(bytes)) => arguments.push(format!("    data={}.encode(\"utf-8\"),", python(&String::from_utf8_lossy(bytes)))),
        Some(RequestPayload::File(file)) => arguments.push(format!("    data=open({}, \"rb\"),", quoted(&file.path))),
        Some(RequestPayload::Multipart { parts, .. }) => {
            let rows = parts.iter().map(|part| {
                let kind = if part.content_type.is_empty() { String::new() } else { format!(", {}", quoted(&part.content_type)) };
                match &part.content {
                    PartContent::Text(text) => format!("        ({}, (None, {}{kind})),", quoted(&part.name), python(text)),
                    PartContent::File(file) => format!("        ({}, ({}, open({}, \"rb\"){kind})),", quoted(&part.name), quoted(file.file_name()), quoted(&file.path)),
                }
            });
            arguments.push(format!("    files=[\n{}\n    ],", rows.collect::<Vec<_>>().join("\n")));
        }
    }
    if !request.settings.follow_redirects {
        arguments.push("    allow_redirects=False,".into());
    }
    if !request.settings.verify_tls {
        arguments.push("    verify=False,".into());
    }
    format!("import requests\n\nresponse = requests.request(\n{}\n)\nprint(response.status_code, response.text)", arguments.join("\n"))
}
