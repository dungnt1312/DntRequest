//! Shared by the tests of hooks around a send: a collection with a real server, hooks in real files and the real vault.

#![allow(dead_code)]

pub mod unattended;

use crate::common::{Fixture, Seen, echo_server, path};
use req_core::caller_policy::Caller;
use req_core::folder_settings::FolderSettings;
use req_core::hook_approvals::{WaitingHook, approve_hook};
use req_core::hook_chain::hooks_of_request;
use req_core::hook_run_note::HookRunNote;
use req_core::request_hooks::Hooks;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_query::LogDetail;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, SendQuestion, send_saved};
use std::sync::{Arc, Mutex};

pub const REQUEST: &str = "shop/auth/orders";

pub struct Shop {
    pub f: Fixture,
    pub base: String,
    pub port: u16,
    pub seen: Seen,
    pub log: Arc<RequestLog>,
    pub ctx: SendContext,
    pub asked: Arc<Mutex<Vec<SendQuestion>>>,
}

pub fn hooks(before: &str, after: &str) -> Hooks {
    Hooks { before: before.into(), after: after.into(), ..Default::default() }
}

/// `shop` with `dev` (visible `base`, secret `token`), the folder `auth` in it and no hook. Every question gets a yes.
pub fn shop() -> Shop {
    shop_on(echo_server())
}

/// Answers what `answer` makes of `URL\nheaders\nbody`, and notes that.
pub fn answering(answer: impl Fn(&str) -> (u16, String) + Send + 'static) -> (String, u16, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let headers: String = request.headers().iter().map(|h| format!("{}: {}\n", h.field, h.value)).collect();
            let got = format!("{}\n{headers}{body}", request.url());
            log.lock().unwrap().push(got.clone());
            let (status, text) = answer(&got);
            let _ = request.respond(tiny_http::Response::from_string(text).with_status_code(status));
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

pub fn shop_on((base, port, seen): (String, u16, Seen)) -> Shop {
    let f = Fixture::new();
    f.shop_dev(&base, port);
    std::fs::create_dir_all(f.ws.root().join("shop/auth")).unwrap();
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let questions = asked.clone();
    let mut ctx = SendContext::new(
        f.ws.clone(),
        Arc::new(move |q: &SendQuestion| {
            questions.lock().unwrap().push(q.clone());
            true
        }),
    );
    ctx.log = Some(log.clone());
    Shop { f, base, port, seen, log, ctx, asked }
}

/// `GET {{base}}/orders` with these scripts.
pub fn request(before: &str, after: &str) -> RequestDoc {
    RequestDoc { url: "{{base}}/orders".into(), hooks: hooks(before, after), ..Default::default() }
}

pub fn with_header(mut doc: RequestDoc, name: &str, value: &str) -> RequestDoc {
    doc.headers.push(KeyValue::new(name, value));
    doc
}

pub fn error_of(outcome: &SendOutcome) -> String {
    match outcome {
        SendOutcome::Sent { .. } => String::new(),
        SendOutcome::Blocked { reason, .. } | SendOutcome::Denied { reason, .. } => reason.clone(),
        SendOutcome::Failed { error, .. } => error.clone(),
    }
}

impl Shop {
    /// Somebody writes the hooks of a folder into its file.
    pub fn write_folder(&self, folder: &str, before: &str, after: &str) {
        let folder = path(folder);
        let settings = self.f.ws.read_folder_settings(&folder).unwrap();
        self.f.ws.write_folder_settings(&folder, &FolderSettings { hooks: hooks(before, after), ..settings }).unwrap();
    }

    /// Somebody writes the request into its file.
    pub fn write(&self, doc: &RequestDoc) {
        self.f.ws.write_request(&path(REQUEST), doc).unwrap();
    }

    pub fn waiting(&self) -> Vec<WaitingHook> {
        self.waiting_at(REQUEST)
    }

    pub fn waiting_at(&self, request: &str) -> Vec<WaitingHook> {
        let request = path(request);
        hooks_of_request(&self.f.ws, &request, &self.f.ws.read_request(&request).unwrap()).unwrap().waiting
    }

    pub fn waiting_names(&self) -> Vec<String> {
        self.waiting().iter().map(|hook| hook.place.to_string()).collect()
    }

    /// The user reads each script and says yes.
    pub fn approve(&self) {
        for hook in self.waiting() {
            approve_hook(&self.f.ws, "shop", &hook.place, &hook.now).unwrap();
        }
    }

    /// The request as it is in its file.
    pub fn send_as(&self, caller: Caller) -> SendOutcome {
        let request = path(REQUEST);
        send_saved(&self.ctx, &request, &self.f.ws.read_request(&request).unwrap(), Some("dev"), caller)
    }

    pub fn send(&self) -> SendOutcome {
        self.send_as(Caller::User)
    }

    /// Writes `doc`, approves what waits and sends it.
    pub fn send_approved(&self, doc: &RequestDoc, caller: Caller) -> SendOutcome {
        self.write(doc);
        self.approve();
        self.send_as(caller)
    }

    /// What the server got.
    pub fn got(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    /// Somebody writes another request into its file.
    pub fn write_at(&self, at: &str, doc: &RequestDoc) {
        self.f.ws.write_request(&path(at), doc).unwrap();
    }

    /// The paths the server got, in order.
    pub fn paths(&self) -> Vec<String> {
        self.got().iter().map(|got| got.lines().next().unwrap_or_default().to_string()).collect()
    }

    /// Newest first.
    pub fn rows(&self) -> Vec<LogDetail> {
        self.log.flush();
        self.log.query(&LogFilter::default(), 100, 0).unwrap().iter().map(|row| self.log.detail(row.id).unwrap().unwrap()).collect()
    }

    /// Record, log and questions: everything that others than the user get to see.
    pub fn shown(&self, outcome: &SendOutcome) -> String {
        format!("{}\n{:?}\n{:?}", serde_json::to_string(outcome.record()).unwrap(), self.rows(), self.asked.lock().unwrap())
    }
}

pub fn names(notes: &[HookRunNote]) -> Vec<&str> {
    notes.iter().map(|note| note.name.as_str()).collect()
}