//! The part of a hook run that happens on the engine's thread: QuickJS with its limits, the script, and what its
//! failure is called.

use crate::hook_engine_globals::{ScriptApi, install};
use crate::hook_engine_memory::LimitedMemory;
use crate::hook_engine_types::*;
use crate::hook_host_channel::HostLink;
use crate::hook_run_state::HookRun;
use rquickjs::context::EvalOptions;
use rquickjs::convert::Coerced;
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Error, Module, Promise, Runtime, Value};
use std::sync::Arc;

const MAX_STACK: usize = 512 << 10;

/// Stack traces name the script like this; the lines in them are those of the editor.
const FILE_NAME: &str = "hook";

/// The script stands behind this on its first line, so that line numbers stay right and `return` and `await` work.
const RUN: (&str, &str) = ("(async () => { ", "\n})()");

/// The same script in another frame, which is compiled but never run: text that closes one of the two frames does
/// not fit the other, so it is an error instead of a script that runs in parts.
const CHECK: (&str, &str) = ("({ async hook() { ", "\n} })");

pub(crate) fn run_script(mut input: HookInput, run: Arc<HookRun>, link: HostLink) -> Result<(HookRequest, bool), HookError> {
    let script = std::mem::take(&mut input.script);
    refuse_html_comment(&script)?;
    let checked = check(&run, &script);
    if let Some(reason) = run.must_stop() {
        return Err(reason);
    }
    checked?;
    let context = limited_context(&run)?;
    let api = ScriptApi::new(input, run.clone(), link);
    let result = context.with(|ctx| {
        let retry = install(&ctx, &api).catch(&ctx).map_err(|e| name_error(&ctx, e, &script))?;
        let mut options = EvalOptions::default();
        options.filename = Some(FILE_NAME.into());
        let promise: Promise = ctx.eval_with_options(format!("{}{script}{}", RUN.0, RUN.1), options).catch(&ctx).map_err(|e| name_error(&ctx, e, &script))?;
        match promise.finish::<Value>() {
            Ok(returned) => Ok(returned == retry),
            Err(Error::WouldBlock) => Err(HookError::NeverFinished),
            Err(error) => Err(name_error(&ctx, CaughtError::from_error(&ctx, error), &script)),
        }
    });
    // A limit first: the engine only says "interrupted", or nothing at all when the script went on.
    match run.must_stop() {
        Some(reason) => Err(reason),
        None => Ok((api.into_request(), result?)),
    }
}

/// A fresh engine that asks `run` whether it may go on, and takes its memory from it. It keeps its runtime alive.
fn limited_context(run: &Arc<HookRun>) -> Result<Context, HookError> {
    let failed = |e: Error| HookError::Engine(e.to_string());
    let runtime = Runtime::new_with_alloc(LimitedMemory::new(run.clone())).map_err(failed)?;
    runtime.set_max_stack_size(MAX_STACK);
    let watched = run.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || watched.must_stop().is_some())));
    Context::full(&runtime).map_err(failed)
}

/// `<!--` starts a comment in a script but not in a module, so `check` would look at another text than the one that runs.
/// (`-->` does so at the start of a line only, where a module has wrong syntax.)
fn refuse_html_comment(script: &str) -> Result<(), HookError> {
    let Some(at) = script.find("<!--") else { return Ok(()) };
    let line = script[..at].matches('\n').count() as u32 + 1;
    let column = script[..at].rsplit('\n').next().unwrap_or_default().chars().count() as u32 + 1;
    Err(HookError::Syntax { message: r#""<!--" would start a comment here; in a text write "<" + "!--""#.into(), line: Some(line), column: Some(column) })
}

/// Finds wrong syntax. In an engine of its own, where the compiled text is left behind: `import()` would find it.
fn check(run: &Arc<HookRun>, script: &str) -> Result<(), HookError> {
    limited_context(run)?.with(|ctx| {
        let compiled = Module::declare(ctx.clone(), FILE_NAME, format!("{}{script}{}", CHECK.0, CHECK.1));
        compiled.map(|_| ()).catch(&ctx).map_err(|e| name_error(&ctx, e, script))
    })
}

fn name_error<'js>(ctx: &Ctx<'js>, error: CaughtError<'js>, script: &str) -> HookError {
    let exception = match error {
        CaughtError::Error(error) => return HookError::Engine(error.to_string()),
        CaughtError::Value(value) => return HookError::Threw { message: thrown_text(ctx, value), line: None },
        CaughtError::Exception(exception) => exception,
    };
    let message = exception.message().unwrap_or_default();
    let name = exception.as_object().get::<_, Option<Coerced<String>>>("name").ok().flatten().map_or_else(String::new, |name| name.0);
    let place = exception.stack().and_then(|stack| place_in_script(&stack));
    let lines = script.split('\n').count() as u32;
    // Errors thrown while running have the frame of a function in their stack, wrong syntax only the place.
    if name == "SyntaxError" && exception.stack().is_some_and(|stack| stack.trim_start().starts_with("at hook:")) {
        return match place {
            Some((line, _)) if line > lines => HookError::Syntax { message: "the script ends too early, a bracket is not closed".into(), line: Some(lines), column: None },
            Some((1, column)) => HookError::Syntax { message, line: Some(1), column: Some(column.saturating_sub(CHECK.0.len() as u32)) },
            _ => HookError::Syntax { message, line: place.map(|(line, _)| line), column: place.map(|(_, column)| column) },
        };
    }
    let message = if name.is_empty() || name == "Error" { message } else { format!("{name}: {message}") };
    HookError::Threw { message, line: place.map(|(line, _)| line.min(lines)) }
}

/// Something thrown that is no `Error`.
fn thrown_text<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> String {
    if let Some(text) = value.as_string().and_then(|text| text.to_string().ok()) {
        return text;
    }
    let json = ctx.json_stringify(value).ok().flatten().and_then(|json| json.to_string().ok());
    json.unwrap_or_else(|| "something that is not an error was thrown".into())
}

/// Line and column of the innermost frame `at name (hook:3:9)` of the script itself.
fn place_in_script(stack: &str) -> Option<(u32, u32)> {
    stack.lines().find_map(|frame| {
        let (_, place) = frame.rsplit_once("hook:")?;
        let (line, column) = place.trim_end_matches(')').split_once(':')?;
        Some((line.parse().ok()?, column.parse().ok()?))
    })
}
