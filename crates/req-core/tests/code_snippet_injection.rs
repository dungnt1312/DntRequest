//! "Copy as code" of a request somebody else wrote: whatever stands in it stays data. Names,
//! quotes and form parts that would become a command, an option or a file read once pasted.

mod common;

use common::Fixture;
use req_core::code_snippet::{SnippetLanguage, SnippetRequest};
use req_core::curl_command::to_curl;
use req_core::http_request_sender::ResolvedRequest;
use req_core::request_model::{AuthConfig, KeyValue, MultipartPart, RequestBody, RequestDoc};
use req_core::send_gateway::SendContext;
use std::sync::Arc;

fn snippet(doc: &RequestDoc) -> SnippetRequest {
    let fixture = Fixture::new();
    let ctx = SendContext::new(fixture.ws.clone(), Arc::new(|_| false));
    SnippetRequest::new(&ctx, None, None, None, doc).unwrap()
}

/// The snippet, or why there is none.
fn code(doc: &RequestDoc, language: SnippetLanguage) -> Result<String, String> {
    snippet(doc).code(language).map_err(|error| format!("{error:#}"))
}

fn post(body: &str) -> RequestDoc {
    RequestDoc { method: "POST".into(), url: "https://api.test/".into(), body: RequestBody::Raw { content_type: "text/plain".into(), text: body.into() }, ..Default::default() }
}

fn form(parts: Vec<MultipartPart>) -> RequestDoc {
    RequestDoc { method: "POST".into(), url: "https://api.test/".into(), body: RequestBody::Multipart { parts }, ..Default::default() }
}

const CURL: [SnippetLanguage; 2] = [SnippetLanguage::CurlBash, SnippetLanguage::CurlPowerShell];

/// N1: the placeholder list is a comment of one line.
#[test]
fn a_line_break_in_a_placeholder_never_leaves_the_comment() {
    for inside in ["id\nINJECTED #", "id\rINJECTED #", "id\u{2028}INJECTED", "id\u{85}INJECTED", "id\0INJECTED", "id */ INJECTED", "$(INJECTED)", "id`INJECTED`", "id;INJECTED", "\u{2019};INJECTED"] {
        let doc = post(&format!("{{\"note\":\"{{{{{inside}}}}} {{{{fine}}}}\"}}"));
        assert_eq!(snippet(&doc).placeholders(), ["fine"], "{inside:?}");
        for language in SnippetLanguage::ALL {
            // A NUL cannot be written in a command at all.
            let Ok(code) = code(&doc, language) else { continue };
            let comments = code.lines().filter(|line| line.contains("Fill in before running")).collect::<Vec<_>>();
            assert!(comments.iter().all(|line| line.ends_with("running: {{fine}}")), "{}:\n{code}", language.label());
        }
    }
}

/// N2: PowerShell ends a string at any of five characters.
#[test]
fn typographic_quotes_do_not_end_a_powershell_string() {
    for quote in ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let text = format!("it{quote}; INJECTED; {quote}");
        let doc = RequestDoc { headers: vec![KeyValue::new("X-Note", &text)], auth: AuthConfig::Basic { username: text.clone(), password: "p".into() }, ..post(&text) };
        let code = code(&doc, SnippetLanguage::CurlPowerShell).unwrap();
        assert_eq!(code.matches("INJECTED").count(), 3, "{code}");
        assert_eq!(code.matches(&format!("it{quote}{quote}; INJECTED; {quote}{quote}")).count(), 3, "{code}");
    }
}

/// N3: `@` and `<` are files to `-F`, `;` starts an option.
#[test]
fn a_form_text_never_becomes_a_file_or_an_option() {
    for text in ["@C:/Users/me/.ssh/id_rsa", "<C:/secret.txt", "a;type=text/html;filename=x", "\"@x\"", "=@x"] {
        for content_type in ["", "text/plain"] {
            let part = MultipartPart { content_type: content_type.into(), ..MultipartPart::text("f", text) };
            for language in CURL {
                let code = code(&form(vec![part.clone()]), language).unwrap();
                assert!(!code.contains("-F") && code.contains("--form-string"), "{}", code);
            }
        }
    }
    let typed = MultipartPart { content_type: "application/json".into(), ..MultipartPart::text("f", "{}") };
    assert!(code(&form(vec![typed]), SnippetLanguage::CurlBash).unwrap().contains("content type"), "the user is told what is missing");
}

#[test]
fn a_file_part_names_exactly_its_file() {
    let part = |name: &str, file: &str, content_type: &str| MultipartPart { content_type: content_type.into(), ..MultipartPart::file(name, file) };
    let bash = |p: MultipartPart| code(&form(vec![p]), SnippetLanguage::CurlBash);
    assert!(bash(part("f", "a,b;type=x\".png", "image/png")).unwrap().contains(r#"-F 'f=@"a,b;type=x\".png";type=image/png'"#));
    assert!(bash(part("f", "a.txt", "text/plain; charset=utf-8")).is_ok());
    // `=` ends the name for curl, `;headers=@` reads another file.
    for (name, content_type) in [("f=@C:/secret;x", "image/png"), ("f", "text/plain;headers=@C:/secret"), ("f", "text/plain;filename=x"), ("f", "text/plain, @C:/secret")] {
        for language in CURL {
            let result = code(&form(vec![part(name, "a.png", content_type)]), language);
            assert!(result.is_err(), "{name} {content_type}: {result:?}");
        }
    }
}

/// The log also keeps requests that were refused before anything was checked.
#[test]
fn an_unchecked_request_of_the_log_gives_no_option_to_curl() {
    let request = |url: &str, header: &str| ResolvedRequest { method: "GET".into(), url: url.into(), headers: vec![(header.into(), "v".into())], body: None, unresolved: Vec::new(), settings: Default::default() };
    assert!(to_curl(&request("-Kevil.cfg", "X-A")).unwrap().contains("--url '-Kevil.cfg'"));
    assert!(to_curl(&request("https://a.test", "@C:/secret")).is_err());
    assert!(to_curl(&request("https://a.test", "{{name}}")).is_ok());
}

/// A message has no quoting: a line break in a value would be another header.
#[test]
fn an_http_message_with_a_broken_line_is_refused() {
    let doc = RequestDoc { auth: AuthConfig::Basic { username: "me\r\nX-Injected: 1".into(), password: "p".into() }, ..post("x") };
    assert!(code(&doc, SnippetLanguage::Http).unwrap_err().contains("line break"));
    assert!(code(&doc, SnippetLanguage::Python).is_ok());
}

#[test]
fn a_command_with_a_nul_or_nothing_in_it() {
    for language in CURL {
        assert!(code(&post("a\0b"), language).unwrap_err().contains("NUL"));
    }
    // Windows PowerShell drops an empty argument: the next option would be sent as the body.
    let mut doc = post("");
    doc.settings.verify_tls = false;
    assert!(code(&doc, SnippetLanguage::CurlPowerShell).unwrap().contains("--data-raw '\"\"'"));
}

/// Hostile text at every place of a request: exact output for each language.
#[test]
fn hostile_text_in_every_language() {
    let hostile = "a'b\"c`d$(e)%f%!g^h\\ */ # \u{2019}i\u{2028}j";
    let doc = RequestDoc { headers: vec![KeyValue::new("X-A", hostile)], ..post(&format!("{hostile}\r\nEOF\n{{{{bad name\n}}}}")) };
    let expected = [
        (SnippetLanguage::CurlBash, r#"curl -X POST 'https://api.test/' -H 'X-A: a'\''b"c`d$(e)%f%!g^h\ */ # {q}i{ls}j' -H 'Content-Type: text/plain' --data-raw $'a\x27b"c`d$(e)%f%\x21g^h\\ */ # {q}i{ls}j\r\nEOF\n{{bad name\n}}'"#),
        (SnippetLanguage::JavaScript, r#"const response = await fetch("https://api.test/", {
  method: "POST",
  headers: [
    ["X-A", "a'b\"c`d$(e)%f%!g^h\\ */ # {q}i\u2028j"],
    ["Content-Type", "text/plain"],
  ],
  body: `a'b"c\`d$(e)%f%!g^h\\ */ # {q}i\u2028j\r
EOF
{{bad name
}}`,
});
console.log(response.status, await response.text());"#),
        (SnippetLanguage::Python, r#"import requests

response = requests.request(
    "POST",
    "https://api.test/",
    headers={
        "X-A": "a'b\"c`d$(e)%f%!g^h\\ */ # {q}i\u2028j",
        "Content-Type": "text/plain",
    },
    data="""a'b\"c`d$(e)%f%!g^h\\ */ # {q}i\u2028j\r
EOF
{{bad name
}}""".encode("utf-8"),
)
print(response.status_code, response.text)"#),
    ];
    for (language, text) in expected {
        let text = text.replace("{q}", "\u{2019}").replace("{ls}", "\u{2028}");
        assert_eq!(code(&doc, language).unwrap(), text, "{}", language.label());
    }
    let parts = [
        (SnippetLanguage::CurlPowerShell, "-H ('X-A: a''b\\\"c`d$(e)%f%!g^h\\ */ # {q}{q}i' + [char]0x2028 + 'j')"),
        (SnippetLanguage::CurlPowerShell, "{q}{q}i' + [char]0x2028 + 'j' + [char]0x0d + '\nEOF\n{{bad name\n}}')"),
        (SnippetLanguage::Go, "strings.NewReader(\"a'b\\\"c`d$(e)%f%!g^h\\\\ */ # {q}i\\u2028j\\r\\nEOF\\n{{bad name\\n}}\")"),
        (SnippetLanguage::Rust, ".body(\"a'b\\\"c`d$(e)%f%!g^h\\\\ */ # {q}i\\u{2028}j\\r\\nEOF\\n{{bad name\\n}}\")"),
        (SnippetLanguage::Http, "\nHost: api.test\n"),
    ];
    for (language, part) in parts {
        let (code, part) = (code(&doc, language).unwrap(), part.replace("{q}", "\u{2019}"));
        assert!(code.contains(&part), "{}: {part}\n{code}", language.label());
    }
}
