//! `list_cookies` and `clear_cookies`. An agent sees which cookies exist, never what is in them.

use crate::agent_environment_choice::environment_of_call;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, required_str, shown};
use crate::collection_environment_store::CollectionEnvironments;
use crate::cookie_jar_store::{CookieInfo, CookieJarStore, is_of_domain};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};

/// The environment as listed; the one `send_request` would use when none is named.
fn environment_of(ctx: &ToolContext, collection: &str, args: &Value) -> Result<Option<String>> {
    match optional_str(args, "environment")?.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            let found = CollectionEnvironments::open(&ctx.workspace, collection)?.find(name)?;
            Ok(Some(found.ok_or_else(|| anyhow!("environment not found: {name}"))?))
        }
        None => environment_of_call(ctx, collection, None),
    }
}

fn list(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let collection = required_str(args, "collection")?;
    let environment = environment_of(ctx, collection, args)?;
    let cookies = CookieJarStore::open(&ctx.workspace, collection)?.list(environment.as_deref())?;
    Ok(json!({"collection": collection, "environment": environment, "cookies": cookies}))
}

fn domain_of(args: &Value) -> Result<Option<&str>> {
    Ok(optional_str(args, "domain")?.map(str::trim).filter(|d| !d.is_empty()))
}

/// Names are told by `list_cookies`, and written as there.
fn name_of(args: &Value) -> Result<Option<&str>> {
    Ok(optional_str(args, "name")?.map(str::trim).filter(|name| !name.is_empty()))
}

/// The environment and the cookies `clear_cookies` deletes; names only.
pub(crate) fn cookies_to_clear(ctx: &ToolContext, args: &Value) -> Result<(Option<String>, Vec<CookieInfo>)> {
    let collection = required_str(args, "collection")?;
    let environment = environment_of(ctx, collection, args)?;
    let mut cookies = CookieJarStore::open(&ctx.workspace, collection)?.list(environment.as_deref())?;
    let (domain, name) = (domain_of(args)?, name_of(args)?);
    cookies.retain(|cookie| domain.is_none_or(|domain| is_of_domain(domain, &cookie.domain)) && name.is_none_or(|name| name == cookie.name));
    Ok((environment, cookies))
}

fn clear(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let collection = required_str(args, "collection")?;
    let environment = environment_of(ctx, collection, args)?;
    let removed = CookieJarStore::open(&ctx.workspace, collection)?.clear_named(environment.as_deref(), domain_of(args)?, name_of(args)?)?;
    Ok(json!({"collection": collection, "environment": environment, "removed": removed}))
}

fn properties() -> Value {
    json!({
        "collection": {"type": "string", "description": "Collection name (top-level folder)"},
        "environment": {"type": "string", "description": "Name; default is the one selected in the app, else the collection's default"}
    })
}

pub(crate) fn tools() -> [FnTool; 2] {
    [
        FnTool {
            name: "list_cookies",
            description: "List the cookies kept for a collection's environment: name, domain, path, flags and expiry, never the values. They are sent automatically with matching requests: back to the server that set them, or to an allowed host of the collection.",
            parameters: || object_schema(properties(), &["collection"]),
            label: |args| format!("List cookies of {}", shown(args, "collection")),
            run: list,
        },
        FnTool {
            name: "clear_cookies",
            description: "Delete the cookies kept for a collection's environment, for example to log out. With `domain` only those of that domain, with `name` only those of that name; with both just the one.",
            parameters: || {
                let mut properties = properties();
                properties["domain"] = json!({"type": "string", "description": "Domain from list_cookies"});
                properties["name"] = json!({"type": "string", "description": "Name from list_cookies"});
                object_schema(properties, &["collection"])
            },
            label: |args| format!("Clear cookies of {}", shown(args, "collection")),
            run: clear,
        },
    ]
}
