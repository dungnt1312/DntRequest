//! Multipart and binary bodies against real local servers: what goes on the wire, large files,
//! and which files may be sent by whom.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run, run_error};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::curl_command::to_curl;
use req_core::environment_store::VarMap;
use req_core::http_request_sender::resolve_request;
use req_core::request_file_access::allow_picked_file;
use req_core::request_model::{MultipartPart, RequestBody, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::json;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const LARGE: u64 = 200 * 1024 * 1024;

fn context(f: &Fixture) -> SendContext {
    SendContext::new(f.ws.clone(), Arc::new(|_| false))
}

fn post(url: String, body: RequestBody) -> RequestDoc {
    RequestDoc { method: "POST".into(), url, body, ..Default::default() }
}

fn write(f: &Fixture, name: &str, content: &[u8]) {
    std::fs::write(f.ws.root().join(name), content).unwrap();
}

fn user_send(f: &Fixture, doc: &RequestDoc) -> SendOutcome {
    send_saved(&context(f), &path("shop/upload"), doc, Some("dev"), Caller::User)
}

/// Counts the bytes of each upload and tells how many arrived (also when it breaks off).
fn counting_server() -> (String, Receiver<(Option<usize>, u64)>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let (tell, told) = channel();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let announced = request.body_length();
            let mut buffer = vec![0; 1 << 20];
            let mut total = 0;
            while let Ok(read @ 1..) = request.as_reader().read(&mut buffer) {
                total += read as u64;
            }
            let _ = tell.send((announced, total));
            let _ = request.respond(tiny_http::Response::from_string("ok"));
        }
    });
    (base, told)
}

fn large_file(f: &Fixture) {
    // Sparse, so the test does not write 200 MB.
    std::fs::File::create(f.ws.root().join("shop/large.bin")).unwrap().set_len(LARGE).unwrap();
}

#[cfg(windows)]
fn peak_memory() -> u64 {
    let script = format!("(Get-Process -Id {}).PeakWorkingSet64", std::process::id());
    let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

#[test]
fn multipart_parts_on_the_wire() {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    write(&f, "shop/note.txt", b"file text");
    let parts = vec![
        MultipartPart::text("plain", "a {{base}}"),
        MultipartPart { content_type: "application/json".into(), ..MultipartPart::text("typed", "{}") },
        MultipartPart { enabled: false, ..MultipartPart::text("off", "x") },
        MultipartPart::file("doc\"1", "shop/note.txt"),
        MultipartPart { content_type: "image/x-mine".into(), ..MultipartPart::file("pic", "shop/note.txt") },
    ];
    let mut doc = post("{{base}}/up".into(), RequestBody::Multipart { parts });
    doc.headers.push(req_core::request_model::KeyValue::new("Content-Type", "multipart/form-data"));
    let outcome = user_send(&f, &doc);
    assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    let got = seen.lock().unwrap()[0].clone();
    let boundary = got.split("boundary=").nth(1).unwrap().lines().next().unwrap().to_string();
    let part = |head: &str, body: &str| format!("--{boundary}\r\nContent-Disposition: form-data; {head}\r\n\r\n{body}\r\n");
    let expected = [
        part("name=\"plain\"", &format!("a {base}")),
        part("name=\"typed\"\r\nContent-Type: application/json", "{}"),
        part("name=\"doc%221\"; filename=\"note.txt\"\r\nContent-Type: text/plain", "file text"),
        part("name=\"pic\"; filename=\"note.txt\"\r\nContent-Type: image/x-mine", "file text"),
        format!("--{boundary}--\r\n"),
    ]
    .concat();
    assert!(got.ends_with(&expected), "{got}");
    assert_eq!(got.to_lowercase().matches("content-type: multipart").count(), 1);
    let record = outcome.record();
    assert_eq!(record.request_bytes, expected.len());
    let shown = record.request_body.as_deref().unwrap();
    assert!(shown.contains("<file shop/note.txt, 9 bytes>") && !shown.contains("file text") && shown.contains(&boundary), "{shown}");
}

#[test]
fn large_binary_is_streamed() {
    let (base, told) = counting_server();
    let f = Fixture::new();
    f.shop_dev(&base, 1);
    large_file(&f);
    #[cfg(windows)]
    let before = peak_memory();
    let outcome = user_send(&f, &post(base, RequestBody::Binary { path: "shop/large.bin".into(), content_type: String::new() }));
    assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    assert_eq!(told.recv().unwrap(), (Some(LARGE as usize), LARGE));
    assert_eq!(outcome.record().request_bytes as u64, LARGE);
    #[cfg(windows)]
    {
        let grown = peak_memory().saturating_sub(before);
        assert!(grown < LARGE / 2, "memory grew by {grown} bytes");
    }
}

#[test]
fn cancel_stops_an_upload_and_a_silent_server() {
    // Takes the head and a little of the body, then stops reading but keeps the connection.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tell, told) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, tell) = (stream.unwrap(), tell.clone());
            std::thread::spawn(move || {
                let _ = stream.read(&mut [0; 4096]);
                std::thread::sleep(Duration::from_millis(700));
                let mut rest = vec![0; 1 << 20];
                let mut total = 0u64;
                let closed = loop {
                    match stream.read(&mut rest) {
                        Ok(0) | Err(_) => break true,
                        Ok(read) => total += read as u64,
                    }
                };
                let _ = tell.send((closed, total));
            });
        }
    });
    let f = Fixture::new();
    f.shop_dev(&base, 1);
    large_file(&f);
    for body in [RequestBody::Binary { path: "shop/large.bin".into(), content_type: String::new() }, RequestBody::None] {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut ctx = context(&f);
        ctx.cancel = Some(cancel.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let outcome = send_saved(&ctx, &path("shop/upload"), &post(base.clone(), body), None, Caller::User);
        let SendOutcome::Failed { error, .. } = &outcome else { panic!("{outcome:?}") };
        assert_eq!(error, "Cancelled");
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        let (closed, total) = told.recv_timeout(Duration::from_secs(10)).expect("the connection is closed");
        assert!(closed && total < LARGE, "{total}");
    }
}

#[test]
fn missing_and_unknown_files_are_readable_errors() {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let outside = f.dir.join("outside.txt");
    std::fs::write(&outside, "private").unwrap();
    let outside = outside.to_string_lossy().into_owned();
    for (file, expected) in [
        ("shop/none.bin", "file not found in the workspace: shop/none.bin"),
        ("shop", "not a file"),
        ("", "no file is chosen"),
        ("shop/../../outside.txt", "outside the workspace"),
        (outside.as_str(), "choose it with the file button"),
        ("\\\\127.0.0.1\\share\\x", "choose it with the file button"),
    ] {
        for body in [RequestBody::Binary { path: file.into(), content_type: String::new() }, RequestBody::Multipart { parts: vec![MultipartPart::file("f", file)] }] {
            let outcome = user_send(&f, &post(base.clone(), body));
            let SendOutcome::Failed { error, .. } = &outcome else { panic!("{file}: {outcome:?}") };
            assert!(error.contains(expected), "{file}: {error}");
        }
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn outside_files_need_the_users_pick_and_stay_on_allowed_hosts_for_agents() {
    let (base, port, seen) = echo_server();
    let (other, _, other_seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let outside: PathBuf = f.dir.join("picked.txt");
    std::fs::write(&outside, "picked content").unwrap();
    write(&f, "shop/in.txt", b"x");
    assert_eq!(allow_picked_file(&f.ws, &f.ws.root().join("shop").join("in.txt")).unwrap(), "shop/in.txt");
    let written = allow_picked_file(&f.ws, &outside).unwrap();
    assert!(PathBuf::from(&written).is_absolute());
    let doc = post(format!("{base}/up"), RequestBody::Binary { path: written.clone(), content_type: String::new() });
    f.ws.write_request(&path("shop/upload"), &doc).unwrap();
    assert!(matches!(user_send(&f, &doc), SendOutcome::Sent { .. }));
    let elsewhere = RequestDoc { url: other.clone(), ..doc };
    assert!(matches!(user_send(&f, &elsewhere), SendOutcome::Sent { .. }), "the user may send their file anywhere");
    assert_eq!(other_seen.lock().unwrap().len(), 1);

    let ctx = f.context(Caller::Chat);
    assert_eq!(run(&ctx, "send_request", json!({"path": "shop/upload"}))["status"], 200);
    // The agent keeps the user's file but turns the request to its own server.
    run(&ctx, "save_request", json!({"path": "shop/upload", "request": {"url": other}}));
    let error = run_error(&ctx, "send_request", json!({"path": "shop/upload"}));
    assert!(error.contains("outside the workspace"), "{error}");
    assert_eq!((seen.lock().unwrap().len(), other_seen.lock().unwrap().len()), (2, 1));

    for body in [json!({"type": "binary", "path": written}), json!({"type": "multipart", "parts": [{"key": "f", "type": "file", "value": written}]}), json!({"type": "binary", "path": "../data/x"}), json!({"type": "binary", "path": "/etc/passwd"})] {
        let error = run_error(&ctx, "save_request", json!({"path": "shop/mine", "request": {"url": base, "body": body}}));
        assert!(error.contains("inside the workspace"), "{error}");
        run_error(&ctx, "send_request", json!({"request": {"url": base, "body": body}}));
    }
    let sent = run(&ctx, "send_request", json!({"collection": "shop", "request": {"method": "POST", "url": base, "body": {"type": "binary", "path": "shop/in.txt"}}}));
    assert_eq!(sent["status"], 200);
}

#[test]
fn a_secret_in_a_small_file_is_guarded_like_a_body() {
    let (base, _, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, 1);
    write(&f, "shop/config.txt", format!("key={TOKEN}").as_bytes());
    for body in [RequestBody::Binary { path: "shop/config.txt".into(), content_type: String::new() }, RequestBody::Multipart { parts: vec![MultipartPart::text("a", "{{token}}")] }] {
        let outcome = user_send(&f, &post(base.clone(), body));
        assert!(matches!(outcome, SendOutcome::Blocked { .. }), "{outcome:?}");
        assert!(!serde_json::to_string(outcome.record()).unwrap().contains(TOKEN));
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn curl_names_the_files() {
    let multipart = post("http://a.test/".into(), RequestBody::Multipart { parts: vec![MultipartPart::text("a", "@1"), MultipartPart::file("f", "shop/a.png")] });
    assert_eq!(to_curl(&resolve_request(&multipart, &VarMap::new()).unwrap()).unwrap(), "curl -X POST 'http://a.test/' --form-string 'a=@1' -F 'f=@\"shop/a.png\";type=image/png'");
    let binary = post("http://a.test/".into(), RequestBody::Binary { path: "shop/a.pdf".into(), content_type: String::new() });
    assert_eq!(to_curl(&resolve_request(&binary, &VarMap::new()).unwrap()).unwrap(), "curl -X POST 'http://a.test/' -H 'Content-Type: application/pdf' --data-binary '@shop/a.pdf'");
}

fn binary(url: &str, file: &str) -> RequestDoc {
    post(url.into(), RequestBody::Binary { path: file.into(), content_type: String::new() })
}

#[test]
fn an_agent_only_sends_files_of_its_own_collection() {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Allow), ..Default::default() }).unwrap();
    for folder in ["shop/files", "shop two", "src"] {
        std::fs::create_dir_all(f.ws.root().join(folder)).unwrap();
        write(&f, &format!("{folder}/a.txt"), b"content");
    }
    write(&f, "Cargo.toml", b"content");
    let send = |file: &str, caller: Caller| send_saved(&context(&f), &path("shop/upload"), &binary(&base, file), Some("dev"), caller);
    for caller in [Caller::Chat, Caller::Mcp, Caller::Schedule] {
        assert!(matches!(send("shop/files/a.txt", caller), SendOutcome::Sent { .. }), "{caller}");
        for file in ["src/a.txt", "Cargo.toml", "shop two/a.txt", "shop/files/../../src/a.txt"] {
            let SendOutcome::Failed { error, .. } = send(file, caller) else { panic!("{caller}: {file}") };
            assert!(error.contains("own collection folder") || error.contains("outside the workspace"), "{error}");
        }
    }
    assert_eq!(seen.lock().unwrap().len(), 3);
    for file in ["src/a.txt", "Cargo.toml"] {
        assert!(matches!(send(file, Caller::User), SendOutcome::Sent { .. }), "the user's own sends are not affected");
    }
    // Without a collection there is no folder to take files from.
    let error = run_error(&f.context(Caller::Chat), "send_request", json!({"request": {"method": "POST", "url": base, "body": {"type": "binary", "path": "shop/files/a.txt"}}}));
    assert!(error.contains("own collection folder"), "{error}");
}

#[test]
fn a_hidden_file_needs_the_users_pick_and_yes() {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    write(&f, "shop/.env", b"KEY=value");
    write(&f, "shop/.other", b"KEY=value");
    let outside = f.dir.join(".npmrc");
    std::fs::write(&outside, "key=value").unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let send = |file: &str, caller: Caller, answer: bool| {
        let asked = asked.clone();
        let ctx = SendContext::new(f.ws.clone(), Arc::new(move |q| {
            asked.lock().unwrap().push(q.details.hidden_files.clone());
            answer
        }));
        send_saved(&ctx, &path("shop/upload"), &binary(&base, file), Some("dev"), caller)
    };
    // A saved request that names it is not enough.
    assert!(matches!(send("shop/.env", Caller::User, true), SendOutcome::Failed { error, .. } if error.contains("file button")));
    assert_eq!(allow_picked_file(&f.ws, &f.ws.root().join("shop").join(".env")).unwrap(), "shop/.env");
    let written = allow_picked_file(&f.ws, &outside).unwrap();
    for file in ["shop/.env", written.as_str()] {
        assert!(matches!(send(file, Caller::User, false), SendOutcome::Denied { .. }), "the environment allows the user, the file still asks");
        assert!(matches!(send(file, Caller::User, true), SendOutcome::Sent { .. }), "{file}");
        for caller in [Caller::Chat, Caller::Schedule] {
            assert!(matches!(send(file, caller, true), SendOutcome::Failed { error, .. } if error.contains("only be sent by the user")), "{caller}: {file}");
        }
    }
    assert!(matches!(send("shop/.other", Caller::User, true), SendOutcome::Failed { .. }), "only the file that was picked");
    assert_eq!(asked.lock().unwrap().iter().map(|files| files.len()).collect::<Vec<_>>(), [1, 1, 1, 1]);
    assert_eq!(asked.lock().unwrap()[0], ["shop/.env"]);
    assert_eq!(seen.lock().unwrap().len(), 2);
    let mut agent = f.context(Caller::Mcp);
    agent.confirm_send = Arc::new(|_| true);
    f.ws.write_request(&path("shop/upload"), &binary(&base, "shop/.env")).unwrap();
    let report = run(&agent, "run_collection", json!({"path": "shop", "environment": "dev"}));
    assert!(report["results"][0]["error"].as_str().unwrap().contains("only be sent by the user"), "{report}");
}
