//! A `HookHost` for the engine tests that answers from maps, and short ways to run a script.

use crate::hook_engine::{StuckThreads, run_hook_within};
use crate::hook_engine_types::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct TestHost {
    pub values: BTreeMap<String, String>,
    pub sent: Vec<(String, Vec<(String, String)>)>,
    pub refreshed: Vec<String>,
    /// How long a send takes.
    pub send_time: Duration,
    pub threads: Vec<std::thread::ThreadId>,
}

impl TestHost {
    pub fn with(values: &[(&str, &str)]) -> Self {
        let values = values.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        Self { values, ..Default::default() }
    }
}

impl HookHost for TestHost {
    fn value(&mut self, name: &str) -> HookReply<Option<String>> {
        self.threads.push(std::thread::current().id());
        if name == "locked" { Err("locked is not available".to_string().into()) } else { Ok(self.values.get(name).cloned()) }
    }

    fn set_value(&mut self, name: &str, value: &str, _: &HookReads) -> HookReply<()> {
        if name == "locked" {
            return Err("locked cannot be written".to_string().into());
        }
        self.values.insert(name.into(), value.into());
        Ok(())
    }

    /// A new value each time, as a command that prints a token gives.
    fn refresh(&mut self, name: &str) -> HookReply<()> {
        self.refreshed.push(name.into());
        let value = self.values.get_mut(name).ok_or_else(|| format!("{name} is not a command"))?;
        value.push_str("-new");
        Ok(())
    }

    fn send(&mut self, path: &str, vars: &[(String, String)], _: &HookReads) -> HookReply<HookResponse> {
        std::thread::sleep(self.send_time);
        self.sent.push((path.into(), vars.to_vec()));
        if path == "missing" { Err("there is no request \"missing\"".to_string().into()) } else { Ok(response(201, &format!(r#"{{"path":"{path}"}}"#))) }
    }
}

pub(crate) fn request() -> HookRequest {
    HookRequest {
        method: "POST".into(),
        url: "https://api.example.com/items?a=1%2F2&b=x+y&a=3&flag#top".into(),
        headers: vec![("Accept".into(), "text/plain".into()), ("X-Many".into(), "one".into()), ("x-many".into(), "two".into())],
        body: HookBody::Text(r#"{"n":1}"#.into()),
    }
}

pub(crate) fn response(status: u16, body: &str) -> HookResponse {
    HookResponse { status, headers: vec![("Content-Type".into(), "application/json".into())], body: body.into(), time_ms: 42 }
}

pub(crate) fn before(script: &str) -> HookInput {
    HookInput { stage: HookStage::Before, script: script.into(), request: request(), response: None, secrets: HookSecrets::default() }
}

pub(crate) fn after(script: &str) -> HookInput {
    HookInput { stage: HookStage::After, script: script.into(), request: request(), response: Some(response(401, r#"{"error":"expired"}"#)), secrets: HookSecrets::default() }
}

/// With a run time of its own, and a count of stuck threads that no other test shares.
pub(crate) fn run_for(milliseconds: u64, input: HookInput, host: &mut TestHost) -> HookOutcome {
    let limits = HookLimits { run_time: Duration::from_millis(milliseconds), ..HookLimits::DEFAULT };
    run_hook_within(limits, own_count(), input, host, None)
}

pub(crate) fn run_cancelled_by(cancel: Arc<AtomicBool>, input: HookInput) -> HookOutcome {
    run_hook_within(HookLimits::DEFAULT, own_count(), input, &mut TestHost::default(), Some(cancel))
}

pub(crate) fn own_count() -> &'static StuckThreads {
    Box::leak(Box::default())
}

pub(crate) fn run(input: HookInput, host: &mut TestHost) -> HookOutcome {
    run_hook_within(HookLimits::DEFAULT, own_count(), input, host, None)
}

/// The console of a script that must succeed.
#[track_caller]
pub(crate) fn printed(input: HookInput, host: &mut TestHost) -> Vec<String> {
    let outcome = run(input, host);
    assert_eq!(error_text(&outcome), "");
    outcome.console
}

pub(crate) fn error_text(outcome: &HookOutcome) -> String {
    outcome.error.as_ref().map(ToString::to_string).unwrap_or_default()
}
