//! Puts the script API into a fresh context: Rust functions, dressed up by `hook_api_prelude.js`, which also takes
//! away everything that turns text into code.

use crate::hook_api_console::add_console;
use crate::hook_api_helpers::add_helpers;
use crate::hook_api_request::{add_request, response_object};
use crate::hook_engine_types::*;
use crate::hook_host_channel::HostLink;
use crate::hook_run_state::HookRun;
use crate::hook_secret_reads::SecretReads;
use rquickjs::context::EvalOptions;
use rquickjs::{Ctx, Exception, Function, IntoJs, Object, Result, Value};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const PRELUDE: &str = include_str!("hook_api_prelude.js");

/// What the functions of one run work on.
pub(crate) struct ScriptApi {
    stage: HookStage,
    request: Rc<RefCell<HookRequest>>,
    response: Option<HookResponse>,
    run: Arc<HookRun>,
    link: HostLink,
    reads: Rc<SecretReads>,
}

impl ScriptApi {
    /// Without the script of `input`.
    pub fn new(input: HookInput, run: Arc<HookRun>, link: HostLink) -> Self {
        let reads = Rc::new(SecretReads::new(input.secrets, &input.request, run.clone()));
        Self { stage: input.stage, request: Rc::new(RefCell::new(input.request)), response: input.response, run, link, reads }
    }

    pub fn into_request(self) -> HookRequest {
        self.request.borrow().clone()
    }
}

/// Throws the message of a refused call in the script.
pub(crate) fn or_throw<T>(ctx: &Ctx<'_>, result: std::result::Result<T, String>) -> Result<T> {
    result.map_err(|message| Exception::throw_message(ctx, &message))
}

/// Gives back what `retry()` returns.
pub(crate) fn install<'js>(ctx: &Ctx<'js>, api: &ScriptApi) -> Result<Value<'js>> {
    let host = Object::new(ctx.clone())?;
    add_request(&host, api.stage, &api.request, &api.run, &api.reads)?;
    add_helpers(&host, &api.run)?;
    add_console(&host, &api.run)?;
    add_host_calls(&host, &api.run, &api.link, &api.reads)?;
    let response = match (api.stage, &api.response) {
        (HookStage::After, Some(response)) => response_object(ctx, response.clone(), &api.run, &api.reads)?.into_value(),
        _ => Value::new_undefined(ctx.clone()),
    };
    let mut options = EvalOptions::default();
    options.filename = Some("prelude".into());
    let prelude: Function = ctx.eval_with_options(PRELUDE, options)?;
    prelude.call((host, response))
}

fn add_host_calls<'js>(host: &Object<'js>, run: &Arc<HookRun>, link: &HostLink, reads: &Rc<SecretReads>) -> Result<()> {
    let ctx = host.ctx();
    let (for_run, for_link) = (run.clone(), link.clone());
    host.set("value", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| {
        or_throw(&ctx, for_run.hand_over([&name]))?;
        let name = name.trim().to_string();
        let asked = name.clone();
        let value = or_throw(&ctx, for_link.ask(&for_run, move |host| host.value(&asked)))?;
        if value.is_some() {
            for_run.trace().read.insert(name);
        }
        Result::Ok(value)
    })?)?;
    let (for_run, for_link) = (run.clone(), link.clone());
    host.set("setValue", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String, value: String| {
        or_throw(&ctx, for_run.hand_over([&name, &value]))?;
        let (written, reads) = (name.clone(), for_run.reads());
        or_throw(&ctx, for_link.ask(&for_run, move |host| host.set_value(&written, &value, &reads)))?;
        for_run.note_set(name);
        Result::Ok(())
    })?)?;
    let (for_run, for_link) = (run.clone(), link.clone());
    host.set("refresh", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| {
        or_throw(&ctx, for_run.hand_over([&name]).and_then(|()| for_run.note_refresh(&name)))?;
        or_throw(&ctx, for_link.ask(&for_run, move |host| host.refresh(&name)))
    })?)?;
    let (for_run, for_link, reads) = (run.clone(), link.clone(), reads.clone());
    host.set("send", Function::new(ctx.clone(), move |ctx: Ctx<'js>, path: String, vars: Vec<Vec<String>>| {
        if for_run.trace().sent.len() >= for_run.limits.sends {
            for_run.stop(HookError::TooManySends);
            return Err(Exception::throw_message(&ctx, &HookError::TooManySends.to_string()));
        }
        or_throw(&ctx, for_run.hand_over(vars.iter().flatten().chain([&path])))?;
        for_run.trace().sent.push(path.clone());
        // Pairs, made by the prelude.
        let vars: Vec<(String, String)> = vars.into_iter().filter_map(|pair| <[String; 2]>::try_from(pair).ok().map(|[name, value]| (name, value))).collect();
        let read = for_run.reads();
        let response = or_throw(&ctx, for_link.ask(&for_run, move |host| host.send(&path, &vars, &read)))?;
        response_object(&ctx, response, &for_run, &reads)?.into_js(&ctx)
    })?)
}
