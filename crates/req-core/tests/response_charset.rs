//! Bodies in the charset their `Content-Type` declares, in the views and in everything an agent reads.

mod common;

use common::{Fixture, TOKEN, contains, path};
use req_core::api_tool_registry::default_registry;
use req_core::caller_policy::Caller;
use req_core::chat_context_attach::response_content;
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::dashboard_panel_store::{Panel, PanelRef};
use req_core::environment_store::{EnvVar, Environment};
use req_core::http_request_sender::ResponseData;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::response_body_analysis::{BodyShape, analyze_body};
use req_core::response_examples_store::{read_example, save_example};
use req_core::response_filter::filter_response;
use req_core::response_value_rule::ValueRule;
use req_core::value_panel_approvals::save_panel_of_user;
use serde_json::{Value, json};
use std::sync::Arc;

fn response(content_type: &str, body: &[u8]) -> ResponseData {
    ResponseData { status: 200, headers: vec![("Content-Type".into(), content_type.into())], body: body.to_vec(), ..Default::default() }
}

fn utf16(text: &str, big: bool) -> Vec<u8> {
    text.encode_utf16().flat_map(|unit| if big { unit.to_be_bytes() } else { unit.to_le_bytes() }).collect()
}

/// The shown text and the note about its charset.
fn shown(content_type: &str, body: &[u8]) -> (String, Option<String>) {
    let data = response(content_type, body);
    let analyzed = analyze_body(&data).unwrap();
    assert_eq!(data.body, body, "the bytes to save stay");
    (analyzed.raw.to_string(), analyzed.charset)
}

#[test]
fn every_named_charset_is_decoded() {
    let some = |name: &str| Some(name.to_string());
    for (content_type, body, text, charset) in [
        ("text/html; charset=ISO-8859-1", b"caf\xe9 \xa3".to_vec(), "caf\u{e9} \u{a3}", "ISO-8859-1"),
        ("text/plain;charset=\"windows-1252\"", b"\x93quoted\x94 \x80".to_vec(), "\u{201c}quoted\u{201d} \u{20ac}", "windows-1252"),
        ("text/plain; format=flowed; Charset = shift_jis", b"\x93\xfa\x96\x7b".to_vec(), "\u{65e5}\u{672c}", "shift_jis"),
        ("text/plain; charset=gbk", b"\xd6\xd0\xce\xc4".to_vec(), "\u{4e2d}\u{6587}", "gbk"),
        ("text/plain; charset=utf-16", utf16("caf\u{e9}", false), "caf\u{e9}", "utf-16"),
        ("text/plain; charset=utf-16be", utf16("caf\u{e9}", true), "caf\u{e9}", "utf-16be"),
    ] {
        assert_eq!(shown(content_type, &body), (text.to_string(), some(charset)), "{content_type}");
    }
}

#[test]
fn a_byte_order_mark_wins_over_the_header() {
    let marked = |mark: &[u8], body: Vec<u8>| [mark.to_vec(), body].concat();
    let big = shown("text/plain; charset=ISO-8859-1", &marked(b"\xfe\xff", utf16("caf\u{e9}", true)));
    assert_eq!(big, ("caf\u{e9}".into(), Some("UTF-16BE".into())));
    assert_eq!(shown("text/plain; charset=utf-16", &marked(b"\xfe\xff", utf16("a\u{e9}", true))).0, "a\u{e9}");
    assert_eq!(shown("text/plain; charset=utf-8", &marked(b"\xff\xfe", utf16("a\u{e9}", false))).0, "a\u{e9}");
    assert_eq!(shown("text/plain; charset=gbk", "\u{feff}caf\u{e9}".as_bytes()), ("\u{feff}caf\u{e9}".into(), None));
}

#[test]
fn garbage_becomes_replacement_characters_and_never_panics() {
    assert!(shown("text/plain; charset=shift_jis", b"ok \x81").0.starts_with("ok \u{fffd}"));
    assert_eq!(shown("text/plain; charset=utf-16", b"\x41\x00\x42").0, "A\u{fffd}");
    let mut seed = 7u32;
    let noise: Vec<u8> = (0..4096).map(|_| { seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345); (seed >> 16) as u8 | 1 }).collect();
    for charset in ["ISO-8859-1", "windows-1252", "shift_jis", "gbk", "utf-16", "iso-2022-jp", "big5", "euc-kr", "utf-7", "nonsense", ""] {
        for len in [0, 1, 2, 3, 4096] {
            let data = response(&format!("text/html; charset={charset}"), &noise[..len]);
            analyze_body(&data).unwrap();
            data.head_text();
        }
    }
}

#[test]
fn without_a_usable_charset_nothing_changes() {
    for content_type in ["text/html", "text/html; charset=nonsense", "text/html; charset=utf-8", "text/html; charset"] {
        assert_eq!(analyze_body(&response(content_type, b"caf\xe9")).unwrap().shape, BodyShape::Binary, "{content_type}");
        assert_eq!(shown(content_type, "caf\u{e9}".as_bytes()), ("caf\u{e9}".into(), None), "{content_type}");
    }
    // Plain ASCII was not converted, so there is nothing to say; a picture is no text in any charset.
    assert_eq!(shown("text/html; charset=ISO-8859-1", b"cafe"), ("cafe".into(), None));
    assert_eq!(analyze_body(&response("application/zip; charset=ISO-8859-1", b"PK\x03\x04\x00\xe9")).unwrap().shape, BodyShape::Binary);
}

#[test]
fn json_in_another_charset_can_be_filtered() {
    let analyzed = analyze_body(&response("application/json; charset=ISO-8859-1", b"{\"city\":\"Malm\xf6\"}")).unwrap();
    assert_eq!(analyzed.shape, BodyShape::Json);
    let found = filter_response("$.city", &analyzed.pretty, analyzed.json.as_deref()).unwrap().unwrap();
    assert!(found.text.contains("Malm\u{f6}"), "{}", found.text);
}

/// Answers `body` with this type to everything.
fn server(content_type: &'static str, body: Vec<u8>) -> (String, u16) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let header = tiny_http::Header::from_bytes("Content-Type", content_type).unwrap();
            let _ = request.respond(tiny_http::Response::from_data(body.clone()).with_header(header));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

/// What an agent gets of a request that captures, asserts and charts: every tool result and what is on disk.
fn agent_view(content_type: &'static str, body: Vec<u8>, secret: &str) -> (Value, String) {
    agent_view_with(content_type, body, secret, |_| {})
}

fn agent_view_with(content_type: &'static str, body: Vec<u8>, secret: &str, prepare: impl Fn(&Fixture)) -> (Value, String) {
    let f = Fixture::new();
    let (base, port) = server(content_type, body);
    f.shop_dev(&base, port);
    f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![EnvVar { secret: false, ..EnvVar::new("base", &base) }, EnvVar::new("token", secret)], ..Default::default() }).unwrap();
    prepare(&f);
    let doc: RequestDoc = serde_json::from_value(json!({
        "method": "GET", "url": "{{base}}/",
        "captures": [{"from": "body", "path": "$.session", "into": "session"}],
        "assertions": [{"subject": "body", "path": "$.city", "operator": "equals", "expected": "Malm\u{f6}"}, {"subject": "body", "path": "", "operator": "contains", "expected": "nothing like it"}]
    }))
    .unwrap();
    f.ws.write_request(&path("shop/latin"), &doc).unwrap();
    let rule = ValueRule { path: "$.n".into(), ..Default::default() };
    save_panel_of_user(&f.ws, &PanelRef::new("shop", "n").unwrap(), &Panel { title: "N".into(), request: "shop/latin".into(), response_value: Some(rule), ..Default::default() }).unwrap();
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let mut ctx = f.context(Caller::Mcp);
    ctx.log = Some(log.clone());
    ctx.confirm_send = Arc::new(|_| true);
    let run = |tool: &str, args: Value| default_registry().run(&ctx, tool, &args).unwrap();
    let sent = run("send_request", json!({"path": "shop/latin", "environment": "dev"}));
    let mut seen = vec![sent.to_string(), run("query_request_log", json!({"include_bodies": true})).to_string(), run("run_collection", json!({"path": "shop", "environment": "dev"})).to_string()];
    log.flush();
    let row = log.query(&LogFilter::default(), 1, 0).unwrap()[0].id;
    seen.push(format!("{:?}", log.detail(row).unwrap()));
    // The user's own response, given to the chat or kept as an example.
    let data = response(content_type, &{
        let ResponseData { body, .. } = req_core::http_request_sender::send_request(&req_core::http_request_sender::ResolvedRequest { method: "GET".into(), url: base, headers: Vec::new(), body: None, unresolved: Vec::new(), settings: Default::default() }, std::time::Duration::from_secs(5)).unwrap();
        body
    });
    seen.push(response_content(&data, &workspace_secrets(&f.ws).unwrap()));
    save_example(&f.ws, &path("shop/latin"), "ex", &doc, &data).unwrap();
    seen.push(serde_json::to_string(&read_example(&f.ws, &path("shop/latin"), "ex").unwrap()).unwrap());
    for name in ["monitor.sqlite", "monitor.sqlite-wal"] {
        let bytes = std::fs::read(f.dir.join(name)).unwrap_or_default();
        assert!(!contains(&bytes, secret), "{name}");
    }
    (sent, seen.join("\n"))
}

#[test]
fn a_secret_in_a_latin_1_body_is_masked_wherever_an_agent_reads_it() {
    for secret in [TOKEN, "p\u{e4}ssw\u{f6}rd-1234"] {
        let text = format!("{{\"city\":\"Malm\u{f6}\",\"n\":42,\"session\":\"captured-value-1\",\"token\":\"{secret}\"}}");
        let latin: Vec<u8> = text.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect();
        let (sent, seen) = agent_view("application/json; charset=ISO-8859-1", latin, secret);
        assert!(!seen.contains(secret) && !sent.to_string().contains("captured-value-1"), "{seen}");
        assert!(seen.contains("Malm\u{f6}") && seen.contains("{{token}}"), "{seen}");
        assert_eq!(sent["tests"][0]["passed"], true, "{sent}");
    }
}

/// The bytes hold the secret as it is; the declared charset would show it as other characters.
#[test]
fn a_wrong_charset_cannot_disguise_a_secret() {
    let non_ascii = "p\u{e4}ssw\u{f6}rd-1234";
    let mojibake: String = non_ascii.bytes().map(char::from).collect();
    let (_, seen) = agent_view("text/plain; charset=ISO-8859-1", format!("it is {non_ascii}").into_bytes(), non_ascii);
    assert!(!seen.contains(&mojibake) && !seen.contains("rd-1234"), "{seen}");

    // An echo whose type the caller picks: ASCII read as UTF-16, whole and with an odd last byte.
    for body in [format!("x{TOKEN}"), format!("{TOKEN}x"), format!("xx{TOKEN}")] {
        let units: Vec<u16> = body.as_bytes().chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let disguised = String::from_utf16_lossy(&units);
        let (_, seen) = agent_view("text/plain; charset=utf-16", body.into_bytes(), TOKEN);
        assert!(!seen.contains(&disguised[..9]) && !seen.contains(TOKEN), "{seen}");
        assert!(seen.contains("{{token}}"), "read as UTF-8 instead: {seen}");
    }
    // A lead byte that swallows the first character.
    let (_, seen) = agent_view("text/plain; charset=gbk", [b"\x81", TOKEN.as_bytes()].concat(), TOKEN);
    assert!(!seen.contains(&TOKEN[1..]), "{seen}");
}

/// The secret as the double-byte characters of ISO-2022-JP that its bytes stand for.
fn as_kanji(secret: &str) -> Vec<u8> {
    [b"\x1b$B".as_slice(), secret.as_bytes(), b"\x1b(B"].concat()
}

/// Whether `text`, written in `encoding` again, holds most of `secret`.
fn turns_back(encoding: &'static encoding_rs::Encoding, text: &str, secret: &str) -> bool {
    let (bytes, _, _) = encoding.encode(text);
    contains(&bytes, &secret[2..])
}

/// A secret whose value the agent knows must not make up for one that is disguised, and neither must another
/// place where the same one is readable.
#[test]
fn hits_of_one_secret_do_not_make_up_for_a_disguised_one() {
    let known = |f: &Fixture| f.environments("shop").set_variable("dev", "mine", "AAAABBBB", None).map(drop).unwrap();
    // The escape stands in the middle of `mine`, so only the decoded text shows it.
    let evens = [b"AAAA\x1b(BBBBB ".as_slice(), &as_kanji(TOKEN)].concat();
    let same = [b"tok-9f8e\x1b(B7d6c5b4a ".as_slice(), &as_kanji(TOKEN)].concat();
    for body in [evens, same] {
        let (_, seen) = agent_view_with("text/plain; charset=iso-2022-jp", body, TOKEN, known);
        assert!(!seen.contains(TOKEN) && !turns_back(encoding_rs::ISO_2022_JP, &seen, TOKEN), "{seen}");
        assert!(!seen.contains("tok-9f8e"), "the bytes cannot be shown either: {seen}");
    }
    // The bytes of the letters in one place, the characters of the charset in another.
    let secret = "p\u{e4}ssw\u{f6}rd-1234";
    let latin: Vec<u8> = secret.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect();
    let (_, seen) = agent_view("text/plain; charset=windows-1252", [secret.as_bytes(), b" ", &latin].concat(), secret);
    assert!(!seen.contains("rd-1234"), "{seen}");
}

#[test]
fn no_charset_an_agent_can_name_disguises_a_secret() {
    for (label, encoding, lead) in [("iso-2022-jp", encoding_rs::ISO_2022_JP, b"\x1b$B".as_slice()), ("shift_jis", encoding_rs::SHIFT_JIS, b"\x81"), ("gbk", encoding_rs::GBK, b"\x81"), ("gb18030", encoding_rs::GB18030, b"\x81"), ("big5", encoding_rs::BIG5, b"\xa4"), ("euc-kr", encoding_rs::EUC_KR, b"\x81"), ("euc-jp", encoding_rs::EUC_JP, b"\xa4"), ("utf-16le", encoding_rs::UTF_16LE, b"xx"), ("utf-16be", encoding_rs::UTF_16BE, b"xx"), ("utf-7", encoding_rs::UTF_8, b"+"), ("hz-gb-2312", encoding_rs::UTF_8, b"~{"), ("iso-2022-kr", encoding_rs::UTF_8, b"\x1b$)C\x0e")] {
        // Alone, and with a place where the secret is readable in either form.
        for rest in [Vec::new(), [b" ".as_slice(), TOKEN.as_bytes()].concat(), [b" ".as_slice(), &encoding.encode(TOKEN).0].concat()] {
            let body = [b"ok ".as_slice(), lead, TOKEN.as_bytes(), &rest].concat();
            let (_, seen) = agent_view(Box::leak(format!("text/plain; charset={label}").into_boxed_str()), body, TOKEN);
            assert!(!seen.contains(&TOKEN[1..]) && !turns_back(encoding, &seen, TOKEN), "{label}: {seen}");
        }
    }
    // Japanese text in the escapes of its charset is plain ASCII to look at, so the bytes are no way out.
    let secret = "\u{3072}\u{307f}\u{3064}\u{306e}\u{9375}";
    let bytes = encoding_rs::ISO_2022_JP.encode(secret).0.into_owned();
    let written = String::from_utf8(bytes[3..bytes.len() - 3].to_vec()).unwrap();
    let (_, seen) = agent_view("text/plain; charset=iso-2022-jp", bytes.clone(), secret);
    assert!(seen.contains("{{token}}") && !seen.contains(secret) && !seen.contains(&written), "{seen}");
}

/// An ASCII secret in an East Asian page stands at the same place in both readings, so the page stays readable.
#[test]
fn an_honest_page_in_a_multi_byte_charset_stays_readable() {
    let page = format!("\u{6771}\u{4eac} {TOKEN} \u{5927}\u{962a}");
    let (_, seen) = agent_view("text/plain; charset=shift_jis", encoding_rs::SHIFT_JIS.encode(&page).0.into_owned(), TOKEN);
    assert!(seen.contains("\u{6771}\u{4eac} {{token}} \u{5927}\u{962a}") && !seen.contains(TOKEN), "{seen}");
}
