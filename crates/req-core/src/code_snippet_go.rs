//! Go with `net/http`.

use crate::code_snippet::SnippetRequest;
use crate::code_snippet_text::{go as text_of, quoted};
use crate::request_payload::{PartContent, RequestPayload, quoted as in_header};
use std::collections::BTreeSet;

const CHECK: &str = "\tif err != nil {\n\t\tpanic(err)\n\t}";

pub(crate) fn net_http(snippet: &SnippetRequest) -> String {
    let request = &snippet.request;
    let mut imports: BTreeSet<&str> = ["fmt", "io", "net/http"].into();
    let mut lines: Vec<String> = Vec::new();
    let mut body = "nil";
    match &request.body {
        None => {}
        Some(RequestPayload::Bytes(bytes)) => {
            imports.insert("strings");
            lines.push(format!("\tbody := strings.NewReader({})", text_of(&String::from_utf8_lossy(bytes))));
            body = "body";
        }
        Some(RequestPayload::File(file)) => {
            imports.insert("os");
            lines.push(format!("\tbody, err := os.Open({})\n{CHECK}", quoted(&file.path)));
            body = "body";
        }
        Some(RequestPayload::Multipart { parts, .. }) => {
            imports.extend(["bytes", "mime/multipart"]);
            lines.push("\tbody := &bytes.Buffer{}\n\tform := multipart.NewWriter(body)".into());
            for part in parts {
                if let (PartContent::Text(text), "") = (&part.content, part.content_type.as_str()) {
                    lines.push(format!("\tform.WriteField({}, {})", quoted(&part.name), text_of(text)));
                    continue;
                }
                imports.insert("net/textproto");
                let mut disposition = format!("form-data; name=\"{}\"", in_header(&part.name));
                if let PartContent::File(file) = &part.content {
                    disposition.push_str(&format!("; filename=\"{}\"", in_header(file.file_name())));
                }
                let mut fields = vec![format!("\"Content-Disposition\": {{{}}}", quoted(&disposition))];
                if !part.content_type.is_empty() {
                    fields.push(format!("\"Content-Type\": {{{}}}", quoted(&part.content_type)));
                }
                let content = match &part.content {
                    PartContent::Text(text) => format!("[]byte({})", text_of(text)),
                    PartContent::File(file) => {
                        imports.insert("os");
                        format!("must(os.ReadFile({}))", quoted(&file.path))
                    }
                };
                lines.push(format!("\tmust(must(form.CreatePart(textproto.MIMEHeader{{{}}})).Write({content}))", fields.join(", ")));
            }
            lines.push("\tform.Close()".into());
            body = "body";
        }
    }
    lines.push(format!("\treq, err := http.NewRequest({}, {}, {body})\n{CHECK}", quoted(&request.method), quoted(&request.url)));
    for (name, value) in snippet.headers() {
        // `Host` is a field of its own in Go.
        lines.push(if name.eq_ignore_ascii_case("host") { format!("\treq.Host = {}", quoted(value)) } else { format!("\treq.Header.Add({}, {})", quoted(name), quoted(value)) });
    }
    if body == "body" && matches!(request.body, Some(RequestPayload::Multipart { .. })) {
        lines.push("\treq.Header.Set(\"Content-Type\", form.FormDataContentType())".into());
    }
    if let Some((username, password)) = &snippet.basic {
        lines.push(format!("\treq.SetBasicAuth({}, {})", quoted(username), quoted(password)));
    }
    let mut client = "http.DefaultClient";
    if !request.settings.verify_tls || !request.settings.follow_redirects {
        client = "client";
        lines.push("\tclient := &http.Client{}".into());
        if !request.settings.verify_tls {
            imports.insert("crypto/tls");
            lines.push("\tclient.Transport = &http.Transport{TLSClientConfig: &tls.Config{InsecureSkipVerify: true}}".into());
        }
        if !request.settings.follow_redirects {
            lines.push("\tclient.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }".into());
        }
    }
    lines.push(format!("\tres, err := {client}.Do(req)\n{CHECK}\n\tdefer res.Body.Close()\n\tanswer, err := io.ReadAll(res.Body)\n{CHECK}\n\tfmt.Println(res.StatusCode, string(answer))"));
    let helper = if lines.iter().any(|line| line.contains("must(")) { "\nfunc must[T any](value T, err error) T {\n\tif err != nil {\n\t\tpanic(err)\n\t}\n\treturn value\n}\n" } else { "" };
    let imports: Vec<String> = imports.into_iter().map(|name| format!("\t{name:?}")).collect();
    format!("package main\n\nimport (\n{}\n)\n{helper}\nfunc main() {{\n{}\n}}", imports.join("\n"), lines.join("\n"))
}
