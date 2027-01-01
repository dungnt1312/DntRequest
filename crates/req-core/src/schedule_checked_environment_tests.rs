//! What the user approved is what is sent, also when the environment changes between the check and the
//! send: both phases are called one after the other, with a change in between.

use crate::caller_policy::{Access, CallerPolicy};
use crate::command_line_run::run_from_command_line;
use crate::environment_store::EnvVar;
use crate::request_captures::Capture;
use crate::request_log_store::RequestLog;
use crate::request_model::{KeyValue, RequestDoc};
use crate::schedule_approvals::{LoadedJob, approval_of, load_job, pause_reason, prepare_approval};
use crate::schedule_job::{JobId, RunBy, run_folder, send};
use crate::scheduled_check_store::{ScheduledCheck, save_check};
use crate::common::{Fixture, Seen, TOKEN, echo_server, path};
use std::io::Write;
use std::sync::Arc;

struct Shop {
    f: Fixture,
    seen: Seen,
    /// Another allowed server.
    other: String,
    other_seen: Seen,
}

impl Shop {
    /// `shop/flow/a` goes to `{{base}}` with the visible `{{team}}` ("red") in path and header.
    fn new() -> Self {
        let ((base, port, seen), (other, other_port, other_seen)) = (echo_server(), echo_server());
        let f = Fixture::new();
        f.shop_dev(&base, port);
        f.also_allow(other_port);
        let shop = Self { f, seen, other, other_seen };
        shop.set("team", "red");
        let headers = vec![KeyValue::new("X-Team", "{{team}}"), KeyValue::new("X-Key", "{{token}}")];
        shop.write("shop/flow/a", RequestDoc { url: "{{base}}/{{team}}".into(), headers, ..Default::default() });
        shop
    }

    fn write(&self, at: &str, doc: RequestDoc) {
        self.f.ws.create_folder(&path("shop/flow")).ok();
        self.f.ws.write_request(&path(at), &doc).unwrap();
    }

    fn set(&self, name: &str, value: &str) {
        self.f.environments("shop").set_variable("dev", name, value, Some(false)).unwrap();
    }

    /// What an agent can do at any moment.
    fn change_what_is_visible(&self) {
        self.set("team", "blue");
        self.set("base", &self.other);
    }

    fn log(&self) -> Arc<RequestLog> {
        Arc::new(RequestLog::open(&self.f.dir.join("monitor.sqlite")).unwrap())
    }

    fn check(&self, request: &str, folder: bool) -> JobId {
        save_check(&self.f.ws, ScheduledCheck { request: request.into(), folder, environment: Some("dev".into()), every_minutes: 5, expect_status: 200 }).unwrap();
        JobId::Check(request.into())
    }

    /// The first phase: approved, and found to be so.
    fn checked(&self, request: &str, folder: bool) -> LoadedJob {
        let job = self.check(request, folder);
        prepare_approval(&self.f.ws, &job).unwrap().commit(&self.f.ws).unwrap();
        let loaded = load_job(&self.f.ws, &job).unwrap();
        assert_eq!(pause_reason(&self.f.ws, &job, &loaded).unwrap(), None);
        loaded
    }

    fn assert_sent_as_approved(&self, sends: usize) {
        assert_eq!(self.other_seen.lock().unwrap().len(), 0, "sent to a server nobody approved");
        let seen = self.seen.lock().unwrap();
        assert_eq!(seen.len(), sends);
        assert!(seen.iter().all(|request| request.starts_with("/red\n") && request.contains("x-team: red") && request.contains(TOKEN)), "{seen:?}");
    }
}

#[test]
fn a_scheduled_request_is_sent_with_the_environment_that_was_checked() {
    let shop = Shop::new();
    let loaded = shop.checked("shop/flow/a", false);
    shop.change_what_is_visible();
    let sent = send(&shop.f.ws, &shop.log(), &loaded, &RunBy::Schedule);
    assert!(sent.is_ok(), "{:?}", sent.err());
    shop.assert_sent_as_approved(1);
}

#[test]
fn a_scheduled_folder_is_sent_with_the_environment_that_was_checked() {
    let shop = Shop::new();
    let loaded = shop.checked("shop/flow", true);
    shop.change_what_is_visible();
    run_folder(&shop.f.ws, &shop.log(), &loaded, &RunBy::Schedule).unwrap();
    shop.assert_sent_as_approved(1);
}

/// Changes the environment as soon as the run says that it starts, which is after its check.
struct ChangesOnFirstLine<'a>(&'a Shop, bool);

impl Write for ChangesOnFirstLine<'_> {
    fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
        if !std::mem::replace(&mut self.1, true) {
            self.0.change_what_is_visible();
        }
        Ok(text.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_command_line_run_is_sent_with_the_environment_that_was_checked() {
    let shop = Shop::new();
    shop.f.approve_command_line("shop", Some("dev"));
    let args = ["shop/flow", "--env", "dev"].map(String::from);
    let mut errors = Vec::new();
    let code = run_from_command_line(&args, Some(shop.f.ws.root()), &shop.f.data_dir, &mut ChangesOnFirstLine(&shop, false), &mut errors);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&errors));
    shop.assert_sent_as_approved(1);
}

/// The other way round: the user must not read one address and approve another.
#[test]
fn the_question_shows_what_a_yes_would_store() {
    let shop = Shop::new();
    let base = shop.f.environments("shop").load("dev").unwrap().vars()["base"].clone();
    for (request, folder) in [("shop/flow/a", false), ("shop/flow", true)] {
        shop.set("base", &shop.other);
        let job = shop.check(request, folder);
        let loaded = load_job(&shop.f.ws, &job).unwrap();
        shop.set("base", &base);
        let question = format!("{:?}", approval_of(&shop.f.ws, &job, loaded).unwrap().question);
        assert!(question.contains(&shop.other) && !question.contains(&base), "{question}");
    }
}

/// What the run itself stores is used by its later requests; the rest stays as checked.
#[test]
fn a_run_still_uses_what_it_captured() {
    let shop = Shop::new();
    shop.write("shop/flow/b", RequestDoc { url: "{{base}}/issued-by-the-server".into(), captures: vec![Capture { regex: "^/(.*)".into(), into: "issued".into(), ..Default::default() }], ..Default::default() });
    shop.write("shop/flow/c", RequestDoc { url: "{{base}}/c".into(), headers: vec![KeyValue::new("X-Issued", "{{issued}}")], ..Default::default() });
    let mut dev = shop.f.environments("shop").load("dev").unwrap();
    dev.variables.push(EnvVar::new("issued", "an-older-value"));
    shop.f.environments("shop").save(&dev).unwrap();
    let loaded = shop.checked("shop/flow", true);
    shop.change_what_is_visible();
    run_folder(&shop.f.ws, &shop.log(), &loaded, &RunBy::Schedule).unwrap();
    let seen = shop.seen.lock().unwrap();
    assert!(seen.len() == 3 && seen[2].contains("x-issued: issued-by-the-server"), "{seen:?}");
    assert!(shop.other_seen.lock().unwrap().is_empty());
}

/// Only what the user approved is kept, not a right the user has taken back meanwhile.
#[test]
fn the_policy_and_the_allowed_hosts_of_now_count() {
    let shop = Shop::new();
    let loaded = shop.checked("shop/flow/a", false);
    let denied = || send(&shop.f.ws, &shop.log(), &loaded, &RunBy::Schedule).err().expect("nothing is sent").to_string();
    let hosts = shop.f.trusted("shop").allowed_hosts().to_vec();
    shop.f.trusted("shop").set_allowed_hosts(Vec::new()).unwrap();
    assert!(denied().starts_with("Blocked"));
    shop.f.trusted("shop").set_allowed_hosts(hosts).unwrap();
    shop.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { schedule: Some(Access::Deny), ..Default::default() }).unwrap();
    assert!(denied().starts_with("Denied"));
    assert!(shop.seen.lock().unwrap().is_empty());
}
