//! Shared by the tests of command secrets: a collection whose `token` comes from the real fixture program, which counts
//! its runs, and a server that can refuse tokens.

#![allow(dead_code)]

use crate::common::{Fixture, Seen, path};
use req_core::caller_policy::Caller;
use req_core::command_secret::CommandSecret;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_query::LogDetail;
use req_core::request_log_store::RequestLog;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, SendQuestion, send_saved};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const PROGRAM: &str = env!("CARGO_BIN_EXE_req_command_fixture");
/// The fixture adds the number of the run.
pub const VALUE: &str = "tok-from-command-";

/// Answers 401 (`/status/409`: that one) to an `X-Key` in `refused`; repeats what it got in any case.
pub fn server(refused: Arc<Mutex<Vec<String>>>) -> (u16, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let key = request.headers().iter().find(|h| h.field.equiv("X-Key")).map(|h| h.value.to_string()).unwrap_or_default();
            let echo = format!("{} {key} {body}", request.url());
            log.lock().unwrap().push(echo.clone());
            let status = if refused.lock().unwrap().contains(&key) { request.url().strip_prefix("/status/").and_then(|status| status.parse().ok()).unwrap_or(401) } else { 200 };
            let set = tiny_http::Header::from_bytes("Set-Cookie", format!("answer={status}-cookie; Path=/")).unwrap();
            let _ = request.respond(tiny_http::Response::from_string(echo).with_status_code(status).with_header(set));
        }
    });
    (port, seen)
}

pub fn fixture_command(arguments: &[&str]) -> CommandSecret {
    CommandSecret { program: PROGRAM.into(), arguments: arguments.iter().map(|a| a.to_string()).collect(), ..Default::default() }
}

pub struct Shop {
    pub f: Fixture,
    pub port: u16,
    pub seen: Seen,
    /// Keys the server answers 401 to.
    pub refused: Arc<Mutex<Vec<String>>>,
    pub log: Arc<RequestLog>,
    pub ctx: SendContext,
    pub asked: Arc<Mutex<Vec<SendQuestion>>>,
}

/// `shop` with `dev`: visible `base`, and `token` from a command that takes `slow` ms. Questions are answered `answer`.
pub fn shop_with(slow: u32, answer: bool) -> Shop {
    let refused = Arc::<Mutex<Vec<String>>>::default();
    let (port, seen) = server(refused.clone());
    let f = Fixture::new();
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let questions = asked.clone();
    let mut ctx = SendContext::new(
        f.ws.clone(),
        Arc::new(move |q: &SendQuestion| {
            questions.lock().unwrap().push(q.clone());
            answer
        }),
    );
    ctx.log = Some(log.clone());
    let shop = Shop { f, port, seen, refused, log, ctx, asked };
    shop.f.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    shop.add_environment("dev", slow);
    shop
}

pub fn shop() -> Shop {
    shop_with(0, true)
}

/// A request that carries `{{token}}`.
pub fn request() -> RequestDoc {
    RequestDoc { url: "{{base}}/orders".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() }
}

/// Changes the variable `name` in an environment file, as somebody else would.
pub fn edit_file(f: &Fixture, environment: &str, name: &str, change: impl Fn(&mut serde_json::Value)) {
    let file = f.ws.root().join(format!("shop/environments/{environment}.env.json"));
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    json["variables"].as_array_mut().unwrap().iter_mut().filter(|v| v["key"] == name).for_each(change);
    std::fs::write(file, json.to_string()).unwrap();
}

impl Shop {
    pub fn add_environment(&self, name: &str, slow: u32) {
        let base = EnvVar { secret: false, ..EnvVar::new("base", format!("http://127.0.0.1:{}", self.port)) };
        let store = self.f.environments("shop");
        store.save(&Environment { name: name.into(), variables: vec![base], ..Default::default() }).unwrap();
        let file = self.counter(name);
        store.save_command(name, "token", fixture_command(&["count", file.to_str().unwrap(), &slow.to_string(), VALUE])).unwrap();
    }

    fn counter(&self, environment: &str) -> PathBuf {
        self.f.dir.join(format!("runs-of-{environment}"))
    }

    /// How often the command of `environment` ran.
    pub fn runs(&self, environment: &str) -> usize {
        std::fs::read_to_string(self.counter(environment)).map_or(0, |text| text.lines().count())
    }

    pub fn send_as(&self, doc: &RequestDoc, environment: &str, caller: Caller) -> SendOutcome {
        send_saved(&self.ctx, &path("shop/orders"), doc, Some(environment), caller)
    }

    pub fn send(&self, doc: &RequestDoc) -> SendOutcome {
        self.send_as(doc, "dev", Caller::User)
    }

    /// As after a pull: the file says that `token` comes from a command, and this computer has none.
    pub fn unset(&self) {
        self.f.environments("shop").delete_command("dev", "token").unwrap();
        edit_file(&self.f, "dev", "token", |row| row["source"] = "command".into());
    }

    /// The server no longer takes the value of that run.
    pub fn refuse(&self, run: usize) {
        self.refused.lock().unwrap().push(format!("{VALUE}{run}"));
    }

    /// Newest first.
    pub fn rows(&self) -> Vec<LogDetail> {
        self.log.flush();
        self.log.query(&LogFilter::default(), 100, 0).unwrap().iter().map(|row| self.log.detail(row.id).unwrap().unwrap()).collect()
    }
}

/// The masked record has nothing of `text`.
pub fn assert_hidden(outcome: &SendOutcome, text: &str) {
    let record = serde_json::to_string(outcome.record()).unwrap();
    assert!(!record.contains(text), "{record}");
}
