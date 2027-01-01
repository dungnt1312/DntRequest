//! WebSocket connections against real local servers: the handshake passes the send guard, each
//! message is checked for secrets, the log gets one masked row, and the files behave like requests.

mod command_common;
mod common;
mod tls_common;

use common::{Fixture, TOKEN, path, run, run_error};
use req_core::caller_policy::Caller;
use req_core::host_certificates::{HostCertificate, HostCertificates};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use req_core::send_gateway::SendContext;
use req_core::websocket_messages::Direction;
use req_core::websocket_request::WebSocketDoc;
use req_core::websocket_session::{WebSocketSession, connect};
use req_core::workspace_trash::{list_trash, move_to_trash, restore};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::{Message, accept_hdr};

const HANDSHAKE_COOKIE: &str = "fresh-session-value-1";

/// Repeats every message; `bye` makes it close, `raw` makes it send bytes. Notes what it saw.
fn serve(stream: impl Read + Write, seen: &common::Seen) {
    let note = seen.clone();
    #[allow(clippy::result_large_err)]
    let answer = move |request: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        note.lock().unwrap().push(format!("{} {} {}", request.uri(), header("authorization"), header("sec-websocket-protocol")));
        if header("sec-websocket-protocol").contains("v2") {
            response.headers_mut().insert("Sec-WebSocket-Protocol", "v2".parse().unwrap());
        }
        if request.uri().path() == "/cookie" {
            response.headers_mut().insert("Set-Cookie", format!("sid={HANDSHAKE_COOKIE}").parse().unwrap());
        }
        Ok(response)
    };
    let Ok(mut socket) = accept_hdr(stream, answer) else { return };
    while let Ok(message) = socket.read() {
        if let Message::Text(text) = &message {
            seen.lock().unwrap().push(text.to_string());
        }
        let _ = match message {
            Message::Text(text) if text.as_str() == "bye" => socket.close(Some(CloseFrame { code: 4001.into(), reason: "enough".into() })),
            Message::Text(text) if text.as_str() == "raw" => socket.send(Message::binary(vec![1u8, 2, 3])),
            Message::Text(text) => socket.send(Message::text(format!("echo {text}"))),
            _ => Ok(()),
        };
    }
}

fn echo_server() -> (String, u16, common::Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = common::Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || serve(stream, &log));
        }
    });
    (format!("ws://127.0.0.1:{port}"), port, seen)
}

fn context(fixture: &Fixture) -> SendContext {
    SendContext::new(fixture.ws.clone(), Arc::new(|_| true))
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn received(session: &WebSocketSession, count: usize) {
    wait_for("the answer", || session.log().received >= count);
}

#[test]
fn messages_go_both_ways_and_the_log_gets_one_masked_row() {
    let fixture = Fixture::new();
    let (base, port, seen) = echo_server();
    fixture.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&fixture.dir.join("monitor.sqlite")).unwrap());
    let mut context = context(&fixture);
    context.log = Some(log.clone());
    let doc = WebSocketDoc { url: "{{base}}/live".into(), params: vec![KeyValue::new("room", "a b")], auth: AuthConfig::Bearer { token: "{{token}}".into() }, subprotocols: "v1, v2".into(), ..Default::default() };
    let session = connect(&context, Some(&path("shop/live")), Some("dev"), &doc).unwrap();
    assert_eq!(session.subprotocol.as_deref(), Some("v2"));
    session.send("{\"key\": \"{{token}}\"}").unwrap();
    received(&session, 1);
    session.send("raw").unwrap();
    received(&session, 2);
    assert_eq!(*seen.lock().unwrap(), [format!("/live?room=a%20b Bearer {TOKEN} v1, v2"), format!("{{\"key\": \"{TOKEN}\"}}"), "raw".into()]);
    {
        let log = session.log();
        let shown: Vec<_> = log.messages.iter().map(|m| (m.direction, m.text.as_str(), m.binary, m.bytes)).collect();
        assert_eq!(shown[0], (Direction::Sent, "{\"key\": \"{{token}}\"}", false, 11 + TOKEN.len()), "a sent message is shown as typed");
        assert_eq!(shown[3], (Direction::Received, "", true, 3));
    }
    assert_eq!(log.count(&LogFilter::default()).unwrap(), 0, "the row is written at the end");
    drop(session);
    wait_for("the log row", || {
        log.flush();
        log.count(&LogFilter::default()).unwrap() == 1
    });
    let row = log.query(&LogFilter::default(), 10, 0).unwrap().remove(0);
    let detail = format!("{:?}", log.detail(row.id).unwrap().unwrap());
    assert!(detail.contains("\"WS\"") && detail.contains(&format!("ws://127.0.0.1:{port}/live")), "{detail}");
    assert!(detail.contains("2 message(s) sent, 2 received, closed by the user") && detail.contains("< echo {") && detail.contains("(binary, 3 bytes)"), "{detail}");
    assert!(detail.contains("{{token}}") && !detail.contains(TOKEN), "{detail}");
}

/// N13: the value is new with the handshake, and no jar keeps it.
#[test]
fn a_cookie_of_the_handshake_is_hidden_in_the_log_row() {
    let fixture = Fixture::new();
    let (base, port, _) = echo_server();
    fixture.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&fixture.dir.join("monitor.sqlite")).unwrap());
    let mut context = context(&fixture);
    context.log = Some(log.clone());
    let session = connect(&context, None, None, &WebSocketDoc { url: format!("{base}/cookie"), ..Default::default() }).unwrap();
    session.send(&format!("mine is {HANDSHAKE_COOKIE}")).unwrap();
    received(&session, 1);
    drop(session);
    wait_for("the log row", || {
        log.flush();
        log.count(&LogFilter::default()).unwrap() == 1
    });
    let row = log.query(&LogFilter::default(), 10, 0).unwrap().remove(0);
    let detail = format!("{:?}", log.detail(row.id).unwrap().unwrap());
    assert!(detail.contains("echo mine is {{cookie:sid}}") && !detail.contains(HANDSHAKE_COOKIE), "{detail}");
}

#[test]
fn a_secret_only_travels_to_an_allowed_host() {
    let fixture = Fixture::new();
    let (base, port, seen) = echo_server();
    // Allowed is another port only.
    fixture.shop_dev(&base, 1);
    let connect = |doc: &WebSocketDoc| connect(&context(&fixture), Some(&path("shop/live")), Some("dev"), doc);
    let with_secret = WebSocketDoc { url: "{{base}}".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() };
    let error = connect(&with_secret).err().unwrap();
    assert_eq!(error.add_host, Some(format!("127.0.0.1:{port}")));
    assert!(!error.message.contains(TOKEN) && seen.lock().unwrap().is_empty(), "{}", error.message);

    let session = connect(&WebSocketDoc { url: "{{base}}".into(), ..Default::default() }).unwrap();
    for text in ["{{token}}", &format!("pasted {TOKEN}")] {
        let error = session.send(text).unwrap_err().to_string();
        assert!(error.contains("{{token}}") && !error.contains(TOKEN), "{error}");
    }
    session.send("hello").unwrap();
    received(&session, 1);
    assert_eq!(seen.lock().unwrap()[1..], ["hello".to_string()]);
}

#[test]
fn cookies_of_the_jar_are_guarded_like_in_a_request() {
    let fixture = Fixture::new();
    let (base, port, _) = echo_server();
    fixture.shop_dev(&base, port);
    // A plain HTTP server on another port sets a cookie for the host 127.0.0.1.
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let login = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        let header = "Set-Cookie: sid=cookie-value-123; Path=/".parse::<tiny_http::Header>().unwrap();
        let _ = server.recv().unwrap().respond(tiny_http::Response::empty(200).with_header(header));
    });
    fixture.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{login}")]).unwrap();
    let request = RequestDoc { url: format!("http://127.0.0.1:{login}/"), ..Default::default() };
    req_core::send_gateway::send_saved(&context(&fixture), &path("shop/login"), &request, Some("dev"), Caller::User);
    let error = connect(&context(&fixture), Some(&path("shop/live")), Some("dev"), &WebSocketDoc { url: "{{base}}".into(), ..Default::default() }).err().expect("a cookie on board needs an allowed host");
    assert!(error.message.contains("sid") && !error.message.contains("cookie-value-123"), "{}", error.message);
}

#[test]
fn tls_uses_the_authorities_of_the_app() {
    let fixture = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("wss://localhost:{}", listener.local_addr().unwrap().port());
    let (seen, config) = (common::Seen::default(), tls_common::server_config(false));
    std::thread::spawn({
        let seen = seen.clone();
        move || {
            for stream in listener.incoming().flatten() {
                serve(rustls::StreamOwned::new(rustls::ServerConnection::new(config.clone()).unwrap(), stream), &seen);
            }
        }
    });
    let doc = WebSocketDoc { url, ..Default::default() };
    let error = connect(&context(&fixture), None, None, &doc).err().expect("nobody knows this authority yet");
    assert!(error.message.to_lowercase().contains("certificate"), "{}", error.message);
    let entry = HostCertificate { host: "localhost".into(), ca_file: tls_common::fixture("ca.pem").to_string_lossy().into_owned(), ..Default::default() };
    HostCertificates::save(&fixture.data_dir, entry).unwrap();
    let session = connect(&context(&fixture), None, None, &doc).unwrap();
    session.send("over tls").unwrap();
    received(&session, 1);
    assert_eq!(session.log().messages[1].text, "echo over tls");
}

#[test]
fn how_a_connection_ends_is_told() {
    let fixture = Fixture::new();
    let (base, port, _) = echo_server();
    fixture.shop_dev(&base, port);
    let session = connect(&context(&fixture), None, None, &WebSocketDoc { url: base, ..Default::default() }).unwrap();
    session.send("bye").unwrap();
    wait_for("the close", || session.log().closed.is_some());
    assert_eq!(session.log().closed.as_deref(), Some("closed by the server (code 4001: enough)"));
    assert!(session.send("more").is_err());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let http = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        let _ = stream.read(&mut [0; 4096]);
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    });
    let error = connect(&context(&fixture), None, None, &WebSocketDoc { url: format!("{http}/missing").replace("http", "ws"), ..Default::default() }).err().unwrap();
    assert!(error.message.contains("404"), "{}", error.message);
}

#[test]
fn a_saved_connection_is_an_item_of_the_tree_but_no_request() {
    let fixture = Fixture::new();
    let ws = &fixture.ws;
    let doc = WebSocketDoc { url: "wss://a.test".into(), message: "{\"a\": 1}".into(), ..Default::default() };
    ws.write_websocket(&path("shop/live"), &doc).unwrap();
    assert_eq!(ws.read_websocket(&path("shop/live")).unwrap(), doc);
    assert!(fixture.file("shop/live.ws.json").contains("wss://a.test"));
    assert!(format!("{:?}", ws.tree().unwrap()).contains("method: \"WS\"") && ws.request_paths().unwrap().is_empty());
    assert!(ws.write_request(&path("shop/live"), &RequestDoc::default()).is_err(), "one name, one item");

    ws.rename(&path("shop/live"), &path("shop/feed")).unwrap();
    assert!(ws.is_websocket(&path("shop/feed")) && !ws.exists(&path("shop/live")));
    move_to_trash(ws, &path("shop/feed")).unwrap();
    assert!(!ws.exists(&path("shop/feed")));
    // Its name was taken meanwhile, by the other kind.
    ws.write_request(&path("shop/feed"), &RequestDoc::default()).unwrap();
    let back = restore(ws, &list_trash(ws).unwrap()[0]).unwrap();
    assert_eq!(back.as_str(), "shop/feed (restored)");
    assert_eq!(ws.read_websocket(&back).unwrap(), doc);
    ws.delete(&back).unwrap();
    assert!(!ws.exists(&back) && ws.exists(&path("shop/feed")));
}

#[test]
fn agents_see_the_item_and_can_do_nothing_with_it() {
    let fixture = Fixture::new();
    let (base, port, seen) = echo_server();
    fixture.shop_dev(&base, port);
    fixture.ws.write_websocket(&path("shop/live"), &WebSocketDoc { url: base.clone(), ..Default::default() }).unwrap();
    let ctx = fixture.context(Caller::Mcp);
    assert!(run(&ctx, "list_items", json!({})).to_string().contains("\"websocket\""));
    let outcome = req_core::api_tool_registry::default_registry().run(&ctx, "send_request", &json!({"path": "shop/live"}));
    assert!(outcome.is_err(), "{outcome:?}");
    let inline = req_core::api_tool_registry::default_registry().run(&ctx, "send_request", &json!({"collection": "shop", "request": {"url": base, "settings": {"websocket": true}}}));
    assert!(inline.is_err(), "{inline:?}");
    run_error(&ctx, "save_request", json!({"path": "shop/live", "request": {"url": "http://a.test"}}));
    assert!(seen.lock().unwrap().is_empty());
}

/// The handshake carries no secret, the message does; one typed later that needs another command is refused by name.
#[test]
fn websocket_messages_use_the_fetched_value() {
    let fixture = Fixture::new();
    let (base, port, seen) = echo_server();
    fixture.shop_dev(&base, port);
    let store = fixture.environments("shop");
    for name in ["ticket", "unused"] {
        store.save_command("dev", name, command_common::fixture_command(&["print", &format!("{name}-of-the-command")])).unwrap();
    }
    let log = Arc::new(RequestLog::open(&fixture.dir.join("monitor.sqlite")).unwrap());
    let mut context = context(&fixture);
    context.log = Some(log.clone());
    let doc = WebSocketDoc { url: "{{base}}/live".into(), message: "hello {{ticket}}".into(), ..Default::default() };
    let session = connect(&context, Some(&path("shop/live")), Some("dev"), &doc).unwrap();
    session.send(&doc.message).unwrap();
    received(&session, 1);
    assert_eq!(seen.lock().unwrap().last().unwrap(), "hello ticket-of-the-command");
    let refused = session.send("and {{unused}}").unwrap_err().to_string();
    assert!(refused.contains("\"unused\" comes from a command"), "{refused}");
    assert_eq!(seen.lock().unwrap().len(), 2);
    drop(session);
    wait_for("the log row", || {
        log.flush();
        log.count(&LogFilter::default()).unwrap() == 1
    });
    let row = log.query(&LogFilter::default(), 10, 0).unwrap().remove(0);
    let detail = format!("{:?}", log.detail(row.id).unwrap().unwrap());
    assert!(detail.contains("hello {{ticket}}") && !detail.contains("ticket-of-the-command"), "{detail}");
}

/// No hook runs around a handshake, not even one that waits, and both the connection and its row say so.
#[test]
fn hooks_do_not_run_for_a_websocket() {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let hooks = req_core::request_hooks::Hooks { before: "request.headers.set('Authorization', 'hooked')".into(), after: "a()".into(), ..Default::default() };
    f.ws.write_folder_settings(&path("shop"), &req_core::folder_settings::FolderSettings { hooks, ..Default::default() }).unwrap();
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    let mut ctx = context(&f);
    ctx.log = Some(log.clone());
    let session = connect(&ctx, Some(&path("shop/live")), Some("dev"), &WebSocketDoc { url: "{{base}}/live".into(), ..Default::default() }).unwrap();
    assert!(session.without_hooks);
    drop(session);
    let detail = || {
        log.flush();
        log.query(&LogFilter::default(), 10, 0).unwrap().first().map(|row| log.detail(row.id).unwrap().unwrap())
    };
    wait_for("the log row", || detail().is_some());
    assert!(detail().unwrap().response_body.unwrap().starts_with("Hooks do not run for WebSocket.\n"));
    assert!(!seen.lock().unwrap()[0].contains("hooked"));
}