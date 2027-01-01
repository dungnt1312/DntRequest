//! Nothing a hook says, sets or makes leaves unmasked: not in the record, the log, a question or a later answer.

mod common;
mod hook_common;

use common::{TOKEN, path};
use hook_common::{REQUEST, error_of, request, shop, with_header};
use req_core::caller_policy::Caller;
use req_core::request_model::{RequestBody, RequestDoc};
use req_core::send_gateway::{SendOutcome, send_saved};
use req_core::sent_echo::send_for_user;

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

/// A server that always answers `body` with these headers.
fn answering(body: &'static str, headers: &'static [(&'static str, &'static str)]) -> u16 {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let mut response = tiny_http::Response::from_string(body);
            headers.iter().for_each(|(name, value)| response.add_header(tiny_http::Header::from_bytes(*name, *value).unwrap()));
            let _ = request.respond(response);
        }
    });
    port
}

#[test]
fn everything_a_hook_says_is_masked() {
    let shop = shop();
    let say = "const t = vars.get('token'); console.log(t, encoding.base64Encode(t), encoding.hexEncode(t), encoding.hexEncode(t).toUpperCase(), encoding.urlEncode(t), { t }); console.log([...t].join('\\u200b').length);";
    let throws = [
        "throw new Error('key ' + t)",
        "throw t",
        "throw { message: t }",
        "const e = new Error('x'); e.stack = t; e.name = t; throw e",
        "vars.set(t, 'x')",
        "request.headers.set(t + '\\n', '1')",
        "request.headers.set('X-' + t, '1'); request.query.set(t, '1')",
    ];
    for throw in throws {
        for doc in [request(&format!("{say}{throw}"), ""), request("", &format!("{say}{}", throw.replace("request.", "request?.")))] {
            let outcome = shop.send_approved(&doc, Caller::Mcp);
            let shown = shop.shown(&outcome);
            for secret in [TOKEN.to_string(), hex(TOKEN), hex(TOKEN).to_uppercase()] {
                assert!(!shown.contains(&secret), "{throw}: {shown}");
            }
            assert!(outcome.record().hooks[0].console.starts_with("{{token}} {{token}} {{token}} {{token}}"), "{shown}");
        }
    }
    // The user's own error text is masked as well.
    let outcome = shop.send_approved(&request("throw new Error(vars.get('token'))", ""), Caller::User);
    assert!(error_of(&outcome).ends_with("Line 1: {{token}}"), "{}", error_of(&outcome));
}

#[test]
fn a_signature_is_masked() {
    let shop = shop();
    let script = "const k = vars.get('token'); request.headers.set('X-Hex', crypto.hmacSha256(k, 'a')); request.headers.set('X-B64', crypto.hmacSha256(k, 'a', { encoding: 'base64' })); console.log(crypto.sha256(k));";
    let outcome = shop.send_approved(&request(script, ""), Caller::Mcp);
    assert_eq!(error_of(&outcome), "");
    let header = |name: &str| shop.got()[0].lines().find_map(|line| line.strip_prefix(&format!("{name}: ")).map(String::from)).unwrap();
    let made = [header("x-hex"), header("x-b64")];
    assert_eq!(made[0].len(), 64);
    // The server repeated both.
    let shown = shop.shown(&outcome);
    assert!(shown.contains("x-hex: {{made by a hook}}") && shown.contains("x-b64: {{made by a hook}}"), "{shown}");
    assert_eq!(outcome.record().hooks[0].console, "{{made by a hook}}");
    assert!(made.iter().all(|made| !shown.contains(made)));
    // And repeats them later, to a request without any hook.
    let later = RequestDoc { url: format!("{{{{base}}}}/later?{}", made[0]), body: RequestBody::Raw { content_type: String::new(), text: made[1].clone() }, ..Default::default() };
    let outcome = send_saved(&shop.ctx, &path("shop/later"), &later, Some("dev"), Caller::User);
    let shown = shop.shown(&outcome);
    assert!(shop.got()[1].contains(&made[0]) && made.iter().all(|made| !shown.contains(made)), "{shown}");
}

/// A script can change a secret in ways no mask knows (T14), so the request side names what was set and not its value.
#[test]
fn a_record_never_holds_what_a_hook_set() {
    let shop = shop();
    let reversed: String = TOKEN.chars().rev().collect();
    let script = "const r = [...vars.get('token')].reverse().join(''); request.headers.set('X-Set', r); request.headers.set('X-Own', r); request.url = request.url.replace('/orders', '/' + r); request.query.set('q', r); request.body.setText(r);";
    let doc = RequestDoc {
        method: "POST".into(),
        url: "{{base}}/orders?keep={{token}}&page=2".into(),
        body: RequestBody::Raw { content_type: "text/plain".into(), text: "typed".into() },
        ..with_header(with_header(request(script, ""), "X-Own", "typed"), "X-Kept", "a {{token}}")
    };
    shop.write(&doc);
    shop.approve();
    let (outcome, echo) = send_for_user(&shop.ctx, Some(&path(REQUEST)), &doc, Some("dev"));
    let record = outcome.record();
    assert_eq!(error_of(&outcome), "");
    assert!(shop.got()[0].contains(&reversed));
    assert_eq!(record.url, format!("{}/<set by hook>?keep={{{{token}}}}&page=2&q=<set by hook>", shop.base));
    let header = |name: &str| record.request_headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).unwrap().1.clone();
    assert_eq!([header("X-Set"), header("X-Own"), header("X-Kept"), header("Content-Type")], ["<set by hook>", "<set by hook>", "a {{token}}", "text/plain"]);
    assert_eq!(record.request_body.as_deref(), Some("<set by hook>"));
    assert_eq!(record.hooks[0].changes, ["URL", "query q", "header X-Own", "header X-Set", "body"]);
    let row = shop.rows().remove(0);
    assert!(!format!("{:?}{}{:?}{:?}", record.request_headers, row.row.url, row.request_headers, row.request_body).contains(&reversed));
    // The owner may look, after "Reveal".
    let echo = echo.unwrap();
    assert!(!echo.masked().url.contains(&reversed) && echo.revealed().url.contains(&reversed));
    assert_eq!(echo.revealed().body.as_deref(), Some(reversed.as_str()));
}

/// A server that is not trusted answers with a secret of the collection: the agent learns neither from the answer nor
/// from a hook that has read it.
#[test]
fn output_goes_with_a_withheld_answer() {
    let shop = shop();
    let port = answering("the answer is tok-9f8e7d6c5b4a", &[]);
    let doc = RequestDoc { url: format!("http://127.0.0.1:{port}/"), ..request("", "console.log('length ' + response.text().length); throw new Error('starts with ' + response.text().slice(14, 17))") };
    let outcome = shop.send_approved(&doc, Caller::Mcp);
    let SendOutcome::Sent { record, .. } = &outcome else { panic!("{outcome:?}") };
    let shown = shop.shown(&outcome);
    assert!(!shown.contains("length 31") && !shown.contains("starts with") && !record.response_body.as_ref().unwrap().contains("answer is"), "{shown}");
    assert_eq!(record.hooks.len(), 1, "that it ran is no secret");
}

/// Credentials a server makes up are hidden in the record; a hook that prints them does not bring them back.
#[test]
fn a_credential_of_the_answer_stays_hidden() {
    let shop = shop();
    let port = answering("ok", &[("X-Fresh-Token", "fresh-token-value-1"), ("Set-Cookie", "sid=fresh-cookie-value-1; Path=/"), ("Authorization", "Bearer fresh-bearer-value-1")]);
    let script = "console.log(response.headers.get('X-Fresh-Token'), response.headers.get('set-cookie').split(/[=;]/)[1], response.headers.get('Authorization').split(' ')[1])";
    let doc = RequestDoc { url: format!("http://127.0.0.1:{port}/"), ..request("", script) };
    let outcome = shop.send_approved(&doc, Caller::Mcp);
    let shown = shop.shown(&outcome);
    assert!(!["fresh-token-value", "fresh-cookie-value", "fresh-bearer-value"].iter().any(|value| shown.contains(value)), "{shown}");
}

/// What a capture takes out of the answer is a secret from then on, also in what a hook printed before.
#[test]
fn a_captured_value_is_hidden_in_the_output() {
    let shop = shop();
    let port = answering(r#"{"session":"captured-value-77"}"#, &[]);
    let capture = serde_json::from_value(serde_json::json!({"into": "session", "scope": "run", "source": "body", "path": "$.session"})).unwrap();
    let doc = RequestDoc { url: format!("http://127.0.0.1:{port}/"), captures: vec![capture], ..request("", "console.log(response.json().session)") };
    let outcome = shop.send_approved(&doc, Caller::User);
    assert_eq!(outcome.record().hooks[0].console, "{{session}}", "{:?}", outcome.record());
    assert!(!shop.shown(&outcome).contains("captured-value-77"));
}