//! "Copy as code": the exact text of every generator, that secrets only ever appear by name, and
//! that the snippets run as pasted (for the interpreters found on this machine).

mod common;

use common::{Fixture, TOKEN, path};
use req_core::caller_policy::Caller;
use req_core::code_snippet::{SnippetLanguage, SnippetRequest};
use req_core::environment_store::EnvVar;
use req_core::postman_collection_export::export_postman_v21;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use req_core::request_settings::RequestSettings;
use req_core::send_gateway::{SendContext, send_saved};
use std::process::{Command, Stdio};
use std::sync::Arc;

fn snippet(fixture: &Fixture, doc: &RequestDoc) -> SnippetRequest {
    let ctx = SendContext::new(fixture.ws.clone(), Arc::new(|_| false));
    SnippetRequest::new(&ctx, Some("shop"), Some(&path("shop/a")), Some("dev"), doc).unwrap()
}

fn vault() -> Fixture {
    let fixture = Fixture::new();
    fixture.shop_dev("https://api.test", 443);
    fixture
}

fn json(text: &str) -> RequestBody {
    RequestBody::Raw { content_type: "application/json".into(), text: text.into() }
}

fn secret_post() -> RequestDoc {
    RequestDoc {
        method: "POST".into(),
        url: "{{base}}/items".into(),
        params: vec![KeyValue::new("q", "a b&c")],
        headers: vec![KeyValue::new("X-Quote", "it's \"x\"")],
        auth: AuthConfig::Bearer { token: "{{token}}".into() },
        body: json("{\n  \"note\": \"it's `$HOME` \\\\ {{token}}\"\n}"),
        ..Default::default()
    }
}

#[test]
fn every_language_writes_secrets_by_name() {
    let fixture = vault();
    let snippet = snippet(&fixture, &secret_post());
    assert_eq!(snippet.placeholders(), ["token"]);
    let expected = [
        (SnippetLanguage::CurlBash, r#"# Fill in before running: {{token}}
curl -X POST 'https://api.test/items?q=a%20b%26c' -H 'X-Quote: it'\''s "x"' -H 'Authorization: Bearer {{token}}' -H 'Content-Type: application/json' --data-raw $'{\n  "note": "it\x27s `$HOME` \\\\ {{token}}"\n}'"#),
        (SnippetLanguage::CurlPowerShell, r#"# Fill in before running: {{token}}
& {
  $PSNativeCommandArgumentPassing = 'Legacy'
  curl.exe -X 'POST' `
    'https://api.test/items?q=a%20b%26c' `
    -H 'X-Quote: it''s \"x\"' `
    -H 'Authorization: Bearer {{token}}' `
    -H 'Content-Type: application/json' `
    --data-raw '{
  \"note\": \"it''s `$HOME` \\ {{token}}\"
}'
}"#),
        (SnippetLanguage::Http, r#"POST /items?q=a%20b%26c HTTP/1.1
Host: api.test
X-Quote: it's "x"
Authorization: Bearer {{token}}
Content-Type: application/json

{
  "note": "it's `$HOME` \\ {{token}}"
}"#),
        (SnippetLanguage::JavaScript, r#"// Fill in before running: {{token}}
const response = await fetch("https://api.test/items?q=a%20b%26c", {
  method: "POST",
  headers: [
    ["X-Quote", "it's \"x\""],
    ["Authorization", "Bearer {{token}}"],
    ["Content-Type", "application/json"],
  ],
  body: `{
  "note": "it's \`$HOME\` \\\\ {{token}}"
}`,
});
console.log(response.status, await response.text());"#),
        (SnippetLanguage::Python, r#"# Fill in before running: {{token}}
import requests

response = requests.request(
    "POST",
    "https://api.test/items?q=a%20b%26c",
    headers={
        "X-Quote": "it's \"x\"",
        "Authorization": "Bearer {{token}}",
        "Content-Type": "application/json",
    },
    data="""{
  \"note\": \"it's `$HOME` \\\\ {{token}}\"
}""".encode("utf-8"),
)
print(response.status_code, response.text)"#),
        (SnippetLanguage::Go, r#"// Fill in before running: {{token}}
package main

import (
	"fmt"
	"io"
	"net/http"
	"strings"
)

func main() {
	body := strings.NewReader("{\n  \"note\": \"it's `$HOME` \\\\ {{token}}\"\n}")
	req, err := http.NewRequest("POST", "https://api.test/items?q=a%20b%26c", body)
	if err != nil {
		panic(err)
	}
	req.Header.Add("X-Quote", "it's \"x\"")
	req.Header.Add("Authorization", "Bearer {{token}}")
	req.Header.Add("Content-Type", "application/json")
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		panic(err)
	}
	defer res.Body.Close()
	answer, err := io.ReadAll(res.Body)
	if err != nil {
		panic(err)
	}
	fmt.Println(res.StatusCode, string(answer))
}"#),
        (SnippetLanguage::Rust, r##"// Fill in before running: {{token}}
// Cargo.toml: reqwest = { version = "0.12", features = ["blocking"] }
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = reqwest::blocking::Client::builder().build()?;
    let response = client
        .request(reqwest::Method::POST, "https://api.test/items?q=a%20b%26c")
        .header("X-Quote", "it's \"x\"")
        .header("Authorization", "Bearer {{token}}")
        .header("Content-Type", "application/json")
        .body(r#"{
  "note": "it's `$HOME` \\ {{token}}"
}"#)
        .send()?;
    println!("{} {}", response.status(), response.text()?);
    Ok(())
}"##),
    ];
    for (language, text) in expected {
        let code = snippet.code(language).unwrap();
        assert_eq!(code, text, "{}", language.label());
        assert!(!code.contains(TOKEN));
    }
}

fn upload() -> RequestDoc {
    RequestDoc {
        method: "PUT".into(),
        url: "{{base}}/up".into(),
        auth: AuthConfig::Basic { username: "me".into(), password: "{{token}}".into() },
        body: RequestBody::Multipart { parts: vec![MultipartPart::text("say \"hi\"", "a=1;b"), MultipartPart { content_type: "application/json".into(), ..MultipartPart::text("meta", "{\"a\":1}") }, MultipartPart::file("file", "shop/pic.png")] },
        settings: RequestSettings { verify_tls: false, follow_redirects: false, ..Default::default() },
        ..Default::default()
    }
}

#[test]
fn multipart_basic_auth_and_settings() {
    let fixture = vault();
    let snippet = snippet(&fixture, &upload());
    let expected = [
        (SnippetLanguage::CurlBash, r#"left out here
curl -X PUT 'https://api.test/up' -u 'me:{{token}}' --form-string 'say "hi"=a=1;b' --form-string 'meta={"a":1}' -F 'file=@"shop/pic.png";type=image/png' --insecure"#),
        (SnippetLanguage::CurlPowerShell, r#"    -u 'me:{{token}}' `
    --form-string 'say \"hi\"=a=1;b' `
    --form-string 'meta={\"a\":1}' `
    -F 'file=@\"shop/pic.png\";type=image/png' `
    --insecure"#),
        (SnippetLanguage::JavaScript, r#"import { readFile } from "node:fs/promises";

// The request skips certificate checks, which fetch cannot do.
const form = new FormData();
form.append("say \"hi\"", "a=1;b");
form.append("meta", new Blob(["{\"a\":1}"], { type: "application/json" }));
form.append("file", new Blob([await readFile("shop/pic.png")], { type: "image/png" }), "pic.png");
const response = await fetch("https://api.test/up", {
  method: "PUT",
  headers: [
    ["Authorization", "Basic " + btoa("me:{{token}}")],
  ],
  body: form,
  redirect: "manual",
});"#),
        (SnippetLanguage::Python, r#"    auth=("me", "{{token}}"),
    files=[
        ("say \"hi\"", (None, "a=1;b")),
        ("meta", (None, "{\"a\":1}", "application/json")),
        ("file", ("pic.png", open("shop/pic.png", "rb"), "image/png")),
    ],
    allow_redirects=False,
    verify=False,"#),
        (SnippetLanguage::Go, r#"	form.WriteField("say \"hi\"", "a=1;b")
	must(must(form.CreatePart(textproto.MIMEHeader{"Content-Disposition": {"form-data; name=\"meta\""}, "Content-Type": {"application/json"}})).Write([]byte("{\"a\":1}")))
	must(must(form.CreatePart(textproto.MIMEHeader{"Content-Disposition": {"form-data; name=\"file\"; filename=\"pic.png\""}, "Content-Type": {"image/png"}})).Write(must(os.ReadFile("shop/pic.png"))))
	form.Close()"#),
        (SnippetLanguage::Rust, r#"    let form = Form::new()
        .text("say \"hi\"", "a=1;b")
        .part("meta", Part::text("{\"a\":1}").mime_str("application/json")?)
        .part("file", Part::file("shop/pic.png")?.mime_str("image/png")?);"#),
        (SnippetLanguage::Http, "Authorization: Basic <Base64 of me:{{token}}>\nContent-Type: multipart/form-data; boundary=----ReqStudio"),
    ];
    for (language, part) in expected {
        let code = snippet.code(language).unwrap();
        assert!(code.contains(part), "{}:\n{code}", language.label());
        assert!(!code.contains(TOKEN) && !code.contains("bWU6"), "{code}");
    }
}

#[test]
fn a_secret_typed_into_the_request_is_shown_by_name_and_binary_bodies_name_their_file() {
    let fixture = vault();
    let mut doc = RequestDoc { method: "POST".into(), url: "https://api.test".into(), headers: vec![KeyValue::new("X-Key", TOKEN)], ..Default::default() };
    doc.body = RequestBody::Binary { path: "shop/a.bin".into(), content_type: String::new() };
    let snippet = snippet(&fixture, &doc);
    for language in SnippetLanguage::ALL {
        let code = snippet.code(language).unwrap();
        assert!(!code.contains(TOKEN) && code.contains("{{token}}") && code.contains("shop/a.bin"), "{code}");
    }
    assert!(snippet.code(SnippetLanguage::JavaScript).unwrap().contains("body: await readFile(\"shop/a.bin\")"));
    assert!(snippet.code(SnippetLanguage::Go).unwrap().contains("os.Open(\"shop/a.bin\")"));
    assert!(snippet.code(SnippetLanguage::Python).unwrap().contains("data=open(\"shop/a.bin\", \"rb\")"));
}

/// Characters that some shell or language gives a meaning.
const TRICKY: &str = "it's \"x\" \\ \\\" $HOME `tick` %PATH% {a,b} [1-2] & <b> ; # end\\";

/// Runs `program` in `dir`; `None` when it is not installed here.
fn run(program: &str, args: &[&str], dir: &std::path::Path) -> Option<String> {
    let out = Command::new(program).args(args).current_dir(dir).stdin(Stdio::null()).output().ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{program}: {text}");
    Some(text)
}

#[test]
fn snippets_run_as_pasted() {
    let fixture = Fixture::new();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let seen = common::Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let header = |name: &str| request.headers().iter().find(|h| h.field.to_string().eq_ignore_ascii_case(name)).map(|h| h.value.to_string()).unwrap_or_default();
            log.lock().unwrap().push(format!("{} {}|{}|{}|{body}", request.method(), request.url(), header("X-Tricky"), header("Authorization")));
            let _ = request.respond(tiny_http::Response::from_string("done"));
        }
    });
    std::fs::write(fixture.dir.join("note.txt"), "file content").unwrap();
    let body = format!("{{\n\t\"text\": {}\n}}", serde_json::Value::from(TRICKY));
    let plain = RequestDoc {
        method: "POST".into(),
        url: format!("{base}/run"),
        params: vec![KeyValue::new("q", "a [1] {b}")],
        headers: vec![KeyValue::new("X-Tricky", TRICKY.trim_end())],
        auth: AuthConfig::Basic { username: "me".into(), password: "p\"w".into() },
        body: json(&body),
        ..Default::default()
    };
    let form = RequestDoc { headers: Vec::new(), body: RequestBody::Multipart { parts: vec![MultipartPart::text("tricky", TRICKY), MultipartPart::file("file", "note.txt")] }, ..plain.clone() };
    let mut ran = Vec::new();
    for (doc, is_form) in [(&plain, false), (&form, true)] {
        let ctx = SendContext::new(fixture.ws.clone(), Arc::new(|_| false));
        let snippet = SnippetRequest::new(&ctx, None, None, None, doc).unwrap();
        let file = |name: &str, language: SnippetLanguage| {
            let path = fixture.dir.join(name);
            std::fs::write(&path, snippet.code(language).unwrap()).unwrap();
            path.to_string_lossy().into_owned()
        };
        let script = file("s.ps1", SnippetLanguage::CurlPowerShell);
        let (module, python, go) = (file("s.mjs", SnippetLanguage::JavaScript), file("s.py", SnippetLanguage::Python), file("s.go", SnippetLanguage::Go));
        let has_requests = Command::new("python").args(["-c", "import requests"]).output().is_ok_and(|out| out.status.success());
        let attempts: [(&str, Vec<&str>, bool); 4] = [
            ("powershell", vec!["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &script], cfg!(windows)),
            ("node", vec![&module], true),
            ("python", vec![&python], has_requests),
            ("go", vec!["run", &go], true),
        ];
        if !has_requests && run("python", &["-m", "py_compile", &python], &fixture.dir).is_some() {
            eprintln!("python: only compiled, `requests` is not installed");
        }
        for (program, args, wanted) in attempts {
            if !wanted || run(program, &args, &fixture.dir).is_none() {
                eprintln!("{program}: not available, skipped");
                continue;
            }
            ran.push(program);
            let got = seen.lock().unwrap().pop().unwrap_or_else(|| panic!("{program} sent nothing"));
            assert!(got.starts_with("POST /run?q=a%20[1]%20{b}|") || got.starts_with("POST /run?q=a%20%5B1%5D%20%7Bb%7D|"), "{program}: {got}");
            assert!(got.contains("|Basic bWU6cCJ3|"), "{program}: {got}");
            if is_form {
                assert!(got.contains(&format!("\r\n\r\n{TRICKY}\r\n")) && got.contains("filename=\"note.txt\"") && got.contains("\r\n\r\nfile content\r\n"), "{program}: {got}");
            } else {
                assert!(got.contains(&format!("|{TRICKY}|")) && got.ends_with(&format!("|{body}")), "{program}: {got}");
            }
        }
    }
    eprintln!("ran: {ran:?}");
}

/// GraphQL and OAuth 2 requests, and a value that only a run captured.
#[test]
fn tokens_and_captured_values_never_get_into_a_snippet_or_an_export() {
    let fixture = vault();
    let store = fixture.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new("oauth_access_token", "oauth-token-4411"));
    store.save(&dev).unwrap();
    let (base, port, _) = common::echo_server();
    fixture.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    // The echo of the path is captured for the run only: it is in no environment afterwards.
    let issue = RequestDoc { url: format!("{base}/run-only-value-9035"), captures: vec![Capture { regex: "^/(.*)".into(), into: "issued".into(), scope: CaptureScope::Run, ..Default::default() }], ..Default::default() };
    let sent = send_saved(&SendContext::new(fixture.ws.clone(), Arc::new(|_| false)), &path("shop/issue"), &issue, Some("dev"), Caller::User);
    assert!(sent.record().captures[0].error.is_none(), "{sent:?}");
    let body = RequestBody::Graphql { query: "query Q($t: String) { me }".into(), variables: "{\"t\": \"{{token}}\", \"pasted\": \"run-only-value-9035\"}".into(), operation_name: "Q".into() };
    let doc = RequestDoc { method: "POST".into(), url: "{{base}}/graphql".into(), auth: AuthConfig::Oauth2, body, captures: issue.captures.clone(), ..Default::default() };
    let snippet = snippet(&fixture, &doc);
    assert_eq!(snippet.placeholders(), ["oauth_access_token", "token", "issued"]);
    fixture.ws.write_request(&path("shop/graph"), &doc).unwrap();
    let export = export_postman_v21(&fixture.ws, "shop", Some("dev")).unwrap();
    assert!(export.notes.iter().any(|note| note.contains("captures and assertions")), "{:?}", export.notes);
    let texts = SnippetLanguage::ALL.map(|language| snippet.code(language).unwrap()).into_iter().chain([export.json.to_string()]);
    for text in texts {
        assert!(text.contains("{{oauth_access_token}}") && text.contains("{{token}}") && text.contains("{{issued}}"), "{text}");
        assert!(![TOKEN, "oauth-token-4411", "run-only-value-9035"].iter().any(|secret| text.contains(secret)), "{text}");
    }
}
