//! Every member of the script API: `request`, `response`, `vars`, `send`, `retry`, helpers and `console`.

use crate::hook_engine_types::*;
use crate::hook_test_host::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// The request a before-hook leaves behind.
#[track_caller]
fn changed(script: &str) -> HookRequest {
    let outcome = run(before(script), &mut TestHost::default());
    assert_eq!(error_text(&outcome), "");
    outcome.request
}

#[track_caller]
fn says(input: HookInput, expected: &str) {
    assert_eq!(printed(input, &mut TestHost::default()).join("|"), expected);
}

#[test]
fn method_and_url_can_be_changed() {
    says(before("console.log(request.method, request.url)"), "POST https://api.example.com/items?a=1%2F2&b=x+y&a=3&flag#top");
    let request = changed("request.method = 'patch'; request.url = 'http://other.test:81/x?y=1'");
    assert_eq!((request.method.as_str(), request.url.as_str()), ("PATCH", "http://other.test:81/x?y=1"));
    for bad in ["request.method = 'A B'", "request.method = ''", "request.url = 'items'", "request.url = 'file:///C:/x'", "request.url = null"] {
        let outcome = run(before(bad), &mut TestHost::default());
        assert!(matches!(outcome.error, Some(HookError::Threw { line: Some(1), .. })), "{bad}");
    }
}

#[test]
fn query_edits_keep_order_and_encoding() {
    says(before("console.log(request.query.get('a'), request.query.get('b'), request.query.get('flag') === '', request.query.get('none'))"), "1/2 x y true null");
    let url = |script: &str| changed(script).url;
    assert_eq!(url("request.query.set('b', 'q&r s')"), "https://api.example.com/items?a=1%2F2&b=q%26r%20s&a=3&flag#top");
    // One value per name after a set, at the place of the first one.
    assert_eq!(url("request.query.set('a', 9)"), "https://api.example.com/items?a=9&b=x+y&flag#top");
    assert_eq!(url("request.query.set('new', '\u{f6}')"), "https://api.example.com/items?a=1%2F2&b=x+y&a=3&flag&new=%C3%B6#top");
    assert_eq!(url("request.query.delete('a')"), "https://api.example.com/items?b=x+y&flag#top");
    assert_eq!(url("for (const name of ['a', 'b', 'flag']) request.query.delete(name)"), "https://api.example.com/items#top");
    assert_eq!(url("request.query.delete('none')"), request().url);
}

#[test]
fn headers_ignore_case() {
    says(before("console.log(request.headers.get('ACCEPT'), request.headers.get('X-MANY'), request.headers.get('none'))"), "text/plain one, two null");
    let pairs = |script: &str| changed(script).headers.into_iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join("|");
    assert_eq!(pairs("request.headers.set('X-MANY', 3)"), "Accept=text/plain|X-MANY=3");
    assert_eq!(pairs("request.headers.set('New', 'v')"), "Accept=text/plain|X-Many=one|x-many=two|New=v");
    assert_eq!(pairs("request.headers.delete('x-Many')"), "Accept=text/plain");
    for bad in ["set('A', 'x\\r\\nB: y')", "set('A\\nB', 'x')", "set('A B', 'x')", "set('', 'x')", "set('A', undefined)", "set('A', null)", "set('A', {})"] {
        let outcome = run(before(&format!("request.headers.{bad}")), &mut TestHost::default());
        assert!(matches!(outcome.error, Some(HookError::Threw { .. })), "{bad}");
    }
}

#[test]
fn text_bodies_are_read_and_replaced() {
    says(before("console.log(request.body.text(), request.body.json().n + 1)"), r#"{"n":1} 2"#);
    assert!(changed("request.body.setText('plain')").body == HookBody::Text("plain".into()));
    assert!(changed("request.body.setJson({ b: [1, 'x'], a: null })").body == HookBody::Text(r#"{"b":[1,"x"],"a":null}"#.into()));
    let nothing = HookInput { request: HookRequest { body: HookBody::None, ..request() }, ..before("console.log(request.body.text() === ''); request.body.setText('now')") };
    let outcome = run(nothing, &mut TestHost::default());
    assert!(outcome.console == ["true"] && outcome.request.body == HookBody::Text("now".into()));
}

#[test]
fn a_file_body_has_no_text() {
    let file = |script: &str| HookInput { request: HookRequest { body: HookBody::NotText, ..request() }, ..before(script) };
    says(file("console.log(request.body.text(), request.body.json())"), "null null");
    let outcome = run(file("request.body.setText('x')"), &mut TestHost::default());
    assert_eq!(error_text(&outcome), "Line 1: the body is a file or a form, which a hook cannot replace");
}

#[test]
fn the_request_is_read_only_after() {
    says(after("console.log(request.method, request.query.get('b'), request.headers.get('accept'), request.body.json().n)"), "POST x y text/plain 1");
    for write in ["method = 'GET'", "url = 'http://x.test/'", "query.set('a', '1')", "query.delete('a')", "headers.set('a', '1')", "headers.delete('accept')", "body.setText('x')", "body.setJson(1)"] {
        let outcome = run(after(&format!("request.{write}")), &mut TestHost::default());
        assert_eq!(error_text(&outcome), "Line 1: the request was already sent, a hook after the response cannot change it", "{write}");
        assert!(outcome.request == request());
    }
}

#[test]
fn the_response_is_read() {
    says(after("console.log(response.status, response.headers.get('content-TYPE'), response.headers.get('none'), response.text(), response.json().error, response.timeMs)"), r#"401 application/json null {"error":"expired"} expired 42"#);
}

/// R5-15: a body beyond the memory limit is not copied first.
#[test]
fn a_body_beyond_the_limit_is_not_copied() {
    let input = |script: &str| HookInput { response: Some(response(200, &"x".repeat(33 << 20))), ..after(script) };
    assert_eq!(error_text(&run(input("response.text()"), &mut TestHost::default())), "The hook used more than 32 MB of memory");
    says(input("console.log(response.status)"), "200");
}

#[test]
fn before_has_no_response_and_no_retry() {
    says(before("console.log(typeof response, typeof retry)"), "undefined undefined");
    let outcome = run(before("return retry()"), &mut TestHost::default());
    assert_eq!(error_text(&outcome), "Line 1: ReferenceError: retry is not defined");
}

#[test]
fn only_a_returned_retry_counts() {
    for (script, retry) in [("return retry()", true), ("if (response.status === 401) { await vars.refresh('token'); return retry() }", true), ("retry()", false), ("return true", false), ("return 'retry'", false), ("return {}", false)] {
        let outcome = run(after(script), &mut TestHost::with(&[("token", "old")]));
        assert!(outcome.error.is_none() && outcome.retry == retry, "{script}");
    }
}

#[test]
fn variables_are_read_written_and_refreshed() {
    let mut host = TestHost::with(&[("token", "old"), ("user", "me")]);
    let outcome = run(before("vars.set('made', 7); console.log(vars.get('made'), vars.get('none'), await vars.refresh('token'), vars.get('token'))"), &mut host);
    assert_eq!((error_text(&outcome).as_str(), outcome.console), ("", vec!["7 null undefined old-new".to_string()]));
    assert_eq!((outcome.read.into_iter().collect::<Vec<_>>(), outcome.set), (vec!["made".to_string(), "token".into()], vec!["made".to_string()]));
    assert_eq!((host.refreshed, host.values["made"].as_str()), (vec!["token".to_string()], "7"));
}

#[test]
fn an_error_of_the_host_is_thrown_in_the_script() {
    let mut host = TestHost::default();
    let script = "for (const go of [() => vars.get('locked'), () => vars.set('locked', 'x'), () => vars.refresh('none'), () => send('missing')]) try { await go() } catch (e) { console.log(e.message) }";
    let outcome = run(before(script), &mut host);
    assert_eq!(outcome.console, ["locked is not available", "locked cannot be written", "none is not a command", "there is no request \"missing\""]);
    assert!(outcome.error.is_none() && outcome.set.is_empty() && outcome.read.is_empty() && outcome.sent == ["missing"]);
    let uncaught = run(before("\nawait send('missing')"), &mut host);
    assert_eq!(error_text(&uncaught).replace("Line 2: ", ""), "there is no request \"missing\"");
}

#[test]
fn a_send_gives_a_response() {
    let mut host = TestHost::default();
    let script = "const r = await send('auth/login', { vars: { otp: '123456', n: 5 } }); console.log(r.status, r.json().path, r.headers.get('content-type'), r.timeMs); await send('plain')";
    assert_eq!(printed(before(script), &mut host), ["201 auth/login application/json 42"]);
    let vars = |list: &[(&str, &str)]| list.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect::<Vec<_>>();
    assert_eq!(host.sent, [("auth/login".to_string(), vars(&[("otp", "123456"), ("n", "5")])), ("plain".to_string(), vec![])]);
}

/// RFC 4231, RFC 2202, FIPS 180 and RFC 1321.
#[test]
fn known_vectors_of_hmac_sha_and_md5() {
    let cases = [
        (r"hmacSha256('\x0b'.repeat(20), 'Hi There'", "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"),
        ("hmacSha256('Jefe', 'what do ya want for nothing?'", "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"),
        (r"hmacSha1('\x0b'.repeat(20), 'Hi There'", "b617318655057264e28bc0b6fb378c8ef146be00"),
        ("hmacSha1('Jefe', 'what do ya want for nothing?'", "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"),
        ("sha256('abc'", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        ("md5('abc'", "900150983cd24fb0d6963f7d28e17f72"),
        ("md5(''", "d41d8cd98f00b204e9800998ecf8427e"),
    ];
    for (call, hex) in cases {
        let bytes: Vec<u8> = (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap()).collect();
        let base64 = STANDARD.encode(bytes);
        let outcome = run(before(&format!("console.log(crypto.{call})); console.log(crypto.{call}, {{ encoding: 'hex' }})); console.log(crypto.{call}, {{ encoding: 'base64' }}))")), &mut TestHost::default());
        assert_eq!(outcome.console, [hex, hex, &base64], "{call}");
        // Whichever was asked for, both have to be masked.
        assert!(outcome.derived.contains(&hex.to_string()) && outcome.derived.contains(&base64), "{call}");
    }
}

#[test]
fn hashes_take_text_only_and_not_without_end() {
    for script in ["crypto.hmacSha256(vars.get('none'), 'x')", "crypto.sha256(undefined)", "crypto.md5({})", "crypto.sha256('x', { encoding: 'latin1' })"] {
        assert!(matches!(run(before(script), &mut TestHost::default()).error, Some(HookError::Threw { .. })), "{script}");
    }
    let outcome = run(before("for (let i = 0; ; i++) crypto.md5(String(i % 101))"), &mut TestHost::default());
    assert_eq!(error_text(&outcome), "Line 1: a hook can make at most 100 different signatures and hashes");
}

#[test]
fn encodings_and_time() {
    says(before("console.log(encoding.base64Encode('h\u{f6}?>'), encoding.base64Decode('aMO2Pz4='), encoding.base64Decode('aMO2Pz4'), encoding.base64Decode('Pz8_'))"), "aMO2Pz4= h\u{f6}?> h\u{f6}?> ???");
    says(before("console.log(encoding.urlEncode('a b&\u{f6}/'), encoding.urlDecode('a%20b%26%C3%B6%2F'), encoding.hexEncode('a\u{f6}'))"), "a%20b%26%C3%B6%2F a b&\u{f6}/ 61c3b6");
    for script in ["encoding.base64Decode('***')", "encoding.base64Decode('/////w==')", "encoding.urlDecode('%FF')"] {
        assert!(matches!(run(before(script), &mut TestHost::default()).error, Some(HookError::Threw { .. })), "{script}");
    }
    says(before("console.log(Math.abs(time.now() - Date.now()) < 1000, time.iso().slice(0, 13) === new Date().toISOString().slice(0, 13) || time.iso().endsWith('Z'), typeof time.now())"), "true true number");
    says(before("const [a, b] = [crypto.randomUuid(), crypto.randomUuid()]; console.log(a !== b, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(a))"), "true true");
}

#[test]
fn console_shows_any_value() {
    says(before("console.log('a', 1, true, null, undefined, { b: [1] }, [2], Symbol('s'), 5n)"), r#"a 1 true null undefined {"b":[1]} [2] Symbol(s) 5"#);
    says(before("console.log(new TypeError('bad')); const c = {}; c.c = c; console.log(c); console.log()"), "TypeError: bad|[object Object]|");
}

#[test]
fn line_numbers_are_those_of_the_editor() {
    let error = |script: &str| error_text(&run(before(script), &mut TestHost::default()));
    assert_eq!(error("throw new Error('boom')"), "Line 1: boom");
    assert_eq!(error("const a = 1;\nawait null;\n\nconst f = () => {\n  throw new Error('boom');\n};\nf();"), "Line 5: boom");
    assert_eq!(error("const a = 1;\r\nundefined.x;"), "Line 2: TypeError: cannot read property 'x' of undefined");
    assert_eq!(error("\nrequest.headers.set('A B', 'x');"), "Line 2: \"A B\" is not a header name");
    assert_eq!(error("throw 'text'"), "text");
    assert_eq!(error("throw null"), "null");
    assert_eq!(error("throw { code: 7 }"), r#"{"code":7}"#);
    assert_eq!(error("let c = = 3;"), "Line 1, column 9: unexpected token in expression: '='");
    assert_eq!(error("let a;\nlet c = = 3;"), "Line 2, column 9: unexpected token in expression: '='");
    assert_eq!(error("if (true) {\n  let a;"), "Line 2: the script ends too early, a bracket is not closed");
    assert!(error("let a = 1;\nlet a = 2;").starts_with("Line 2, column "));
    // Text that is no JSON is a mistake while running, not wrong syntax of the script.
    assert!(error("\nJSON.parse('{')").starts_with("Line 2: SyntaxError: "), "{}", error("\nJSON.parse('{')"));
    assert!(error("\nnew RegExp('(')").starts_with("Line 2: SyntaxError: "), "{}", error("\nnew RegExp('(')"));
    // A comment on the last line must not swallow what is put behind the script.
    assert_eq!(error("const a = 1 // the end"), "");
}

/// Section 5.7 of the spec, word for word.
#[test]
fn the_example_of_the_spec_runs() {
    let mut host = TestHost::with(&[("signing_key", "Jefe"), ("token", "old")]);
    let first = r#"
const ts = time.now().toString();
request.headers.set("X-Timestamp", ts);
request.headers.set("X-Signature",
  crypto.hmacSha256(vars.get("signing_key"), ts + (request.body.text() ?? "")));
"#;
    let outcome = run(before(first), &mut host);
    assert_eq!(error_text(&outcome), "");
    let header = |name: &str| outcome.request.headers.iter().find(|(key, _)| key == name).unwrap().1.clone();
    assert!(header("X-Timestamp").parse::<u64>().unwrap() > 1_700_000_000_000);
    assert!(outcome.derived.contains(&header("X-Signature")) && header("X-Signature").len() == 64);
    let second = "if (response.status === 401) {\n  await vars.refresh(\"token\");\n  return retry();\n}";
    let outcome = run(after(second), &mut host);
    assert!(outcome.error.is_none() && outcome.retry && host.refreshed == ["token"]);
}
