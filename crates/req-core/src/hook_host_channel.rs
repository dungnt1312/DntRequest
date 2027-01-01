//! Calls of a script to its `HookHost`. They travel to the thread that called `run_hook`, because the questions of
//! an agent's call are found through a thread-local, and because that thread can give up waiting for the script.

use crate::hook_engine_types::{HookHost, HookRefusal, HookReply};
use crate::hook_run_state::HookRun;
use std::sync::mpsc::{Sender, channel};
use std::time::Instant;

pub(crate) type HostCall = Box<dyn FnOnce(&mut dyn HookHost) + Send>;

/// The end of the engine's thread.
#[derive(Clone)]
pub(crate) struct HostLink {
    calls: Sender<HostCall>,
}

impl HostLink {
    pub fn new(calls: Sender<HostCall>) -> Self {
        Self { calls }
    }

    /// Waits for the answer; the time until it comes is not the script's. An `Err` is to be thrown.
    pub fn ask<T: Send + 'static>(&self, run: &HookRun, call: impl FnOnce(&mut dyn HookHost) -> HookReply<T> + Send + 'static) -> Result<T, String> {
        if let Some(reason) = run.must_stop() {
            return Err(reason.to_string());
        }
        run.count_call()?;
        let asked = Instant::now();
        let (reply, answer) = channel();
        let call: HostCall = Box::new(move |host| {
            let _ = reply.send(call(host));
        });
        // Either end is gone only when the caller gave this script up.
        let gone = || HookRefusal::Thrown("nobody waits for this hook any more".to_string());
        let result = self.calls.send(call).map_err(|_| gone()).and_then(|()| answer.recv().map_err(|_| gone())?);
        run.trace().waited += asked.elapsed();
        result.map_err(|refusal| match refusal {
            HookRefusal::Thrown(text) => text,
            HookRefusal::Stop(reason) => {
                let text = reason.to_string();
                run.stop(reason);
                text
            }
        })
    }
}
