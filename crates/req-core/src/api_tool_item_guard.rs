//! The files the item tools must never touch: a collection's environments and settings, and the
//! folder order.

use crate::item_path::ItemPath;
use anyhow::{Result, ensure};

/// Refuses `<collection>/environments` and everything in it, and the reserved file names.
pub(crate) fn ensure_item_path(path: &ItemPath) -> Result<()> {
    let in_environments = path.parts().nth(1).is_some_and(|part| part.to_lowercase() == "environments");
    ensure!(!in_environments, "{path} belongs to the collection's environments; use the environment tools");
    let in_dashboards = path.parts().nth(1).is_some_and(|part| part.to_lowercase() == "dashboards");
    ensure!(!in_dashboards, "{path} belongs to the collection's dashboards; use the dashboard tools");
    let reserved = path.parts().map(str::to_lowercase).any(|part| part == "collection.json" || part == "folder.json" || part == "order.json" || part.ends_with(".env.json"));
    ensure!(!reserved, "{path} uses a file name reserved by the app");
    Ok(())
}
