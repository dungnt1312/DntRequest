//! `console.log` of a script: whole lines up to the limit, so that a cut never leaves half a secret.

use crate::hook_engine_globals::or_throw;
use crate::hook_engine_types::HookError;
use crate::hook_run_state::HookRun;
use rquickjs::{Ctx, Function, Object, Result};
use std::sync::Arc;

pub(crate) fn add_console<'js>(host: &Object<'js>, run: &Arc<HookRun>) -> Result<()> {
    let run = run.clone();
    host.set("print", Function::new(host.ctx().clone(), move |ctx: Ctx<'js>, line: String| or_throw(&ctx, print(&run, line)))?)
}

fn print(run: &HookRun, line: String) -> std::result::Result<(), String> {
    if let Some(reason) = run.must_stop() {
        return Err(reason.to_string());
    }
    let mut trace = run.trace();
    // One more for the line break; it also ends a script that prints nothing for ever.
    let bytes = trace.console_bytes + line.len() + 1;
    if bytes > run.limits.console_bytes {
        run.stop(HookError::TooMuchOutput);
        return Err(HookError::TooMuchOutput.to_string());
    }
    trace.console_bytes = bytes;
    trace.console.push(line);
    Ok(())
}
