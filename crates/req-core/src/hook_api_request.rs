//! `request` and `response` of a script. Edits are checked like typed ones, and leave alone what they do not name.

use crate::hook_engine_globals::or_throw;
use crate::hook_engine_types::{HookBody, HookRequest, HookResponse, HookStage};
use crate::hook_run_state::HookRun;
use crate::hook_secret_reads::SecretReads;
use crate::url_query_codec::{decode_component, encode_component};
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{Method, Url};
use rquickjs::{Ctx, Function, Object, Result};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

type Refusable<T> = std::result::Result<T, String>;

const ALREADY_SENT: &str = "the request was already sent, a hook after the response cannot change it";

/// All values of `name`, joined as HTTP allows.
fn header(headers: &[(String, String)], name: &str) -> Option<String> {
    let values: Vec<&str> = headers.iter().filter(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str()).collect();
    (!values.is_empty()).then(|| values.join(", "))
}

/// Puts `item` where the first match was and drops the other matches; `None` drops them all.
fn replace_all<T>(items: Vec<T>, mut item: Option<T>, matches: impl Fn(&T) -> bool) -> Vec<T> {
    let mut kept = Vec::with_capacity(items.len() + 1);
    for old in items {
        if matches(&old) { kept.extend(item.take()) } else { kept.push(old) }
    }
    kept.extend(item);
    kept
}

/// Name and value of one `name=value` of a query as a reader sees them.
fn decoded_pair(pair: &str) -> (String, String) {
    let decoded = |text: &str| decode_component(text).unwrap_or_else(|| text.to_string());
    let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
    (decoded(name), decoded(value))
}

impl HookRequest {
    fn bytes(&self) -> usize {
        let body = if let HookBody::Text(text) = &self.body { text.len() } else { 0 };
        self.url.len() + body + self.headers.iter().map(|(name, value)| name.len() + value.len() + size_of::<(String, String)>()).sum::<usize>()
    }

    fn set_method(&mut self, method: &str) -> Refusable<()> {
        let method = method.trim().to_ascii_uppercase();
        Method::from_bytes(method.as_bytes()).map_err(|_| format!("{method:?} is not a method"))?;
        self.method = method;
        Ok(())
    }

    fn parsed_url(&self) -> Refusable<Url> {
        Url::parse(&self.url).map_err(|e| format!("the URL of the request is not valid: {e}"))
    }

    fn set_url(&mut self, url: &str) -> Refusable<()> {
        let url = Url::parse(url.trim()).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host());
        self.url = url.ok_or("a URL starts with http:// or https:// and names a host")?.into();
        Ok(())
    }

    fn query(&self, name: &str) -> Refusable<Option<String>> {
        let url = self.parsed_url()?;
        Ok(url.query().unwrap_or_default().split('&').filter(|pair| !pair.is_empty()).map(decoded_pair).find(|(key, _)| key == name).map(|(_, value)| value))
    }

    /// The other pairs keep their place and their spelling.
    fn edit_query(&mut self, name: &str, value: Option<&str>) -> Refusable<()> {
        let mut url = self.parsed_url()?;
        let pairs = url.query().filter(|query| !query.is_empty()).map(|query| query.split('&').map(String::from).collect()).unwrap_or_default();
        let pair = value.map(|value| format!("{}={}", encode_component(name), encode_component(value)));
        let pairs = replace_all(pairs, pair, |old: &String| decoded_pair(old).0 == name);
        url.set_query((!pairs.is_empty()).then(|| pairs.join("&")).as_deref());
        self.url = url.into();
        Ok(())
    }

    fn edit_header(&mut self, name: &str, value: Option<String>) -> Refusable<()> {
        if HeaderName::from_bytes(name.as_bytes()).is_err() {
            return Err(format!("{name:?} is not a header name"));
        }
        if value.as_ref().is_some_and(|value| HeaderValue::from_bytes(value.as_bytes()).is_err()) {
            return Err(format!("the value of header {name} has invalid characters (line break?)"));
        }
        let headers = std::mem::take(&mut self.headers);
        self.headers = replace_all(headers, value.map(|value| (name.to_string(), value)), |(key, _)| key.eq_ignore_ascii_case(name));
        Ok(())
    }

    /// `None` for a file or a form.
    fn body_text(&self) -> Option<String> {
        match &self.body {
            HookBody::None => Some(String::new()),
            HookBody::Text(text) => Some(text.clone()),
            HookBody::NotText => None,
        }
    }

    fn set_body(&mut self, text: String) -> Refusable<()> {
        if self.body == HookBody::NotText {
            return Err("the body is a file or a form, which a hook cannot replace".into());
        }
        self.body = HookBody::Text(text);
        Ok(())
    }
}

pub(crate) fn add_request<'js>(host: &Object<'js>, stage: HookStage, request: &Rc<RefCell<HookRequest>>, run: &Arc<HookRun>, reads: &Rc<SecretReads>) -> Result<()> {
    let ctx = host.ctx();
    // The request is kept outside the engine. A large one may come in, but a script cannot make it grow without end.
    let at_first = request.borrow().bytes();
    // Every getter notes the secrets it gives away.
    let read = || (request.clone(), reads.clone());
    // The one place that knows when a request may be changed.
    let edit = || {
        let (request, run) = (request.clone(), run.clone());
        move |ctx: &Ctx<'js>, change: &dyn Fn(&mut HookRequest) -> Refusable<()>| {
            let changed = {
                let mut request = request.borrow_mut();
                let changed = if stage == HookStage::Before { change(&mut request) } else { Err(ALREADY_SENT.into()) };
                changed.and_then(|()| run.check_size(request.bytes().saturating_sub(at_first)))
            };
            // The script can run code of its own while an error is made, so the request must be free again.
            or_throw(ctx, changed)
        }
    };
    let (r, reads) = read();
    host.set("method", Function::new(ctx.clone(), move || {
        reads.method();
        r.borrow().method.clone()
    })?)?;
    let e = edit();
    host.set("setMethod", Function::new(ctx.clone(), move |ctx: Ctx<'js>, method: String| e(&ctx, &|request| request.set_method(&method)))?)?;
    let (r, reads) = read();
    host.set("url", Function::new(ctx.clone(), move || {
        reads.url();
        r.borrow().url.clone()
    })?)?;
    let e = edit();
    host.set("setUrl", Function::new(ctx.clone(), move |ctx: Ctx<'js>, url: String| e(&ctx, &|request| request.set_url(&url)))?)?;
    let (r, reads) = read();
    host.set("query", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| {
        reads.url();
        let value = r.borrow().query(&name);
        or_throw(&ctx, value)
    })?)?;
    let e = edit();
    host.set("setQuery", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String, value: String| e(&ctx, &|request| request.edit_query(&name, Some(&value))))?)?;
    let e = edit();
    host.set("deleteQuery", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| e(&ctx, &|request| request.edit_query(&name, None)))?)?;
    let (r, reads) = read();
    host.set("header", Function::new(ctx.clone(), move |name: String| {
        let value = header(&r.borrow().headers, &name);
        value.iter().for_each(|_| reads.header(&name));
        value
    })?)?;
    let e = edit();
    host.set("setHeader", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String, value: String| e(&ctx, &|request| request.edit_header(&name, Some(value.clone()))))?)?;
    let e = edit();
    host.set("deleteHeader", Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| e(&ctx, &|request| request.edit_header(&name, None)))?)?;
    let (r, reads) = read();
    host.set("body", Function::new(ctx.clone(), move || {
        reads.body();
        r.borrow().body_text()
    })?)?;
    let e = edit();
    host.set("setBody", Function::new(ctx.clone(), move |ctx: Ctx<'js>, text: String| e(&ctx, &|request| request.set_body(text.clone())))?)
}

/// The body goes into the engine only when the script asks for it: a hook that looks at the status must not run
/// out of memory over a large answer.
pub(crate) fn response_object<'js>(ctx: &Ctx<'js>, response: HookResponse, run: &Arc<HookRun>, reads: &Rc<SecretReads>) -> Result<Object<'js>> {
    let object = Object::new(ctx.clone())?;
    object.set("status", response.status)?;
    object.set("timeMs", response.time_ms as f64)?;
    let of_header = reads.clone();
    object.set("header", Function::new(ctx.clone(), move |name: String| {
        let value = header(&response.headers, &name);
        value.iter().for_each(|value| of_header.answer(value));
        value
    })?)?;
    let (run, reads, noted) = (run.clone(), reads.clone(), Cell::new(false));
    object.set("body", Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
        // Before it is copied.
        or_throw(&ctx, run.check_size(response.body.len()))?;
        // The search takes time with a large one.
        if !noted.replace(true) {
            reads.answer(&response.body);
        }
        Result::Ok(response.body.to_string())
    })?)?;
    Ok(object)
}
