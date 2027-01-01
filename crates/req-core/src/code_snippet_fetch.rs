//! JavaScript `fetch` (browsers and Node 18+).

use crate::code_snippet::SnippetRequest;
use crate::code_snippet_text::{javascript, quoted};
use crate::request_payload::{PartContent, RequestPayload};

pub(crate) fn fetch(snippet: &SnippetRequest) -> String {
    let request = &snippet.request;
    let mut before = Vec::new();
    let reads_files = request.body.as_ref().is_some_and(|body| !body.file_paths().is_empty());
    if reads_files {
        before.push("import { readFile } from \"node:fs/promises\";\n".to_string());
    }
    if !request.settings.verify_tls {
        before.push("// The request skips certificate checks, which fetch cannot do.".into());
    }
    let mut options = vec![format!("  method: {},", quoted(&request.method))];
    let mut headers: Vec<String> = snippet.headers().map(|(name, value)| format!("    [{}, {}],", quoted(name), quoted(value))).collect();
    if let Some((username, password)) = &snippet.basic {
        headers.push(format!("    [\"Authorization\", \"Basic \" + btoa({})],", quoted(&format!("{username}:{password}"))));
    }
    if !headers.is_empty() {
        // A list, not an object: a header may repeat.
        options.push(format!("  headers: [\n{}\n  ],", headers.join("\n")));
    }
    match &request.body {
        None => {}
        Some(RequestPayload::Bytes(bytes)) => options.push(format!("  body: {},", javascript(&String::from_utf8_lossy(bytes)))),
        Some(RequestPayload::File(file)) => options.push(format!("  body: await readFile({}),", quoted(&file.path))),
        Some(RequestPayload::Multipart { parts, .. }) => {
            before.push("const form = new FormData();".into());
            for part in parts {
                let kind = if part.content_type.is_empty() { String::new() } else { format!(", {{ type: {} }}", quoted(&part.content_type)) };
                before.push(match &part.content {
                    PartContent::Text(text) if kind.is_empty() => format!("form.append({}, {});", quoted(&part.name), javascript(text)),
                    PartContent::Text(text) => format!("form.append({}, new Blob([{}]{kind}));", quoted(&part.name), javascript(text)),
                    PartContent::File(file) => format!("form.append({}, new Blob([await readFile({})]{kind}), {});", quoted(&part.name), quoted(&file.path), quoted(file.file_name())),
                });
            }
            options.push("  body: form,".into());
        }
    }
    if !request.settings.follow_redirects {
        options.push("  redirect: \"manual\",".into());
    }
    before.push(format!("const response = await fetch({}, {{\n{}\n}});", quoted(&request.url), options.join("\n")));
    format!("{}\nconsole.log(response.status, await response.text());", before.join("\n"))
}
