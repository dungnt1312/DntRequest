//! `order_items`: the order of the items of one folder, of a collection, or of the collections, in one call.

use crate::api_tool_item_guard::ensure_item_path;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str};
use crate::chat_change::Change;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::workspace_order::{order_after, read_order_text};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub(crate) const ORDER_ITEMS: &str = "order_items";

fn parent_of(args: &Value) -> Result<Option<ItemPath>> {
    let parent = optional_str(args, "parent")?.filter(|text| !text.trim().is_empty()).map(ItemPath::parse).transpose()?;
    parent.iter().try_for_each(ensure_item_path)?;
    Ok(parent)
}

fn names_of(args: &Value) -> Result<Vec<String>> {
    let names = args["names"].as_array().and_then(|names| names.iter().map(|name| name.as_str().map(|name| name.trim().to_string())).collect::<Option<Vec<_>>>());
    let names = names.filter(|names| !names.is_empty()).context("\"names\" must be a list of one or more names")?;
    for (at, name) in names.iter().enumerate() {
        ensure!(!names[..at].iter().any(|earlier| same_name(earlier, name)), "\"{name}\" is in \"names\" twice");
    }
    Ok(names)
}

pub(crate) fn planned_order(ws: &Workspace, args: &Value) -> Result<Change> {
    let (parent, names) = (parent_of(args)?, names_of(args)?);
    let after = order_after(ws, parent.as_ref(), &names)?;
    Ok(Change::Order { before: read_order_text(ws, parent.as_ref()), parent, names, after })
}

/// The tool with the change it made.
pub(crate) fn order_captured(ctx: &ToolContext, args: &Value) -> Result<(Value, Vec<Change>)> {
    let mut change = planned_order(&ctx.workspace, args)?;
    change.apply(&ctx.workspace)?;
    let Change::Order { parent, after, .. } = &change else { unreachable!("planned_order makes no other change") };
    let result = json!({"ordered": true, "parent": parent.as_ref().map_or("", ItemPath::as_str), "names": after});
    Ok((result, vec![change]))
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: ORDER_ITEMS,
        description: "Put the items of a folder, or the collections, in an order: the named ones come first, as listed; the others stay behind them in the order they have. Use it instead of repeated move_item with an index. A name nothing there has is an error, and then nothing changes. The result has the whole new order.",
        parameters: || {
            object_schema(
                json!({
                    "parent": {"type": "string", "description": "Path of the folder or collection; omit or leave empty to order the collections"},
                    "names": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Names of items directly in it (the last part of their path), first to last. A request and a folder of one name stay together"}
                }),
                &["names"],
            )
        },
        label: |args| match args["parent"].as_str() {
            Some(parent) if !parent.trim().is_empty() => format!("Order {parent}"),
            _ => "Order the collections".into(),
        },
        run: |ctx, args| order_captured(ctx, args).map(|(result, _)| result),
    }
}
