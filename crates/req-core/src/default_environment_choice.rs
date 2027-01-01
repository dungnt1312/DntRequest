//! Gives a collection that just received environments (migration, import) a default one, so the
//! picker does not show "No environment". A default that is already set is never changed.

use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::CollectionSettings;
use crate::name_match::same_name;
use crate::workspace_store::Workspace;
use anyhow::Result;

/// `preferred` when the collection has it, else the first environment. Returns the default.
pub fn ensure_default_environment(ws: &Workspace, collection: &str, preferred: Option<&str>) -> Result<Option<String>> {
    let mut settings = CollectionSettings::load_or_create(ws, collection)?;
    if settings.default_environment.is_some() {
        return Ok(settings.default_environment);
    }
    let store = CollectionEnvironments::open(ws, collection)?;
    let chosen = match preferred.map(|name| store.find(name)).transpose()?.flatten() {
        Some(found) => Some(found),
        None => store.list()?.into_iter().next(),
    };
    if chosen.is_some() {
        // `open` may have given the collection a new id.
        settings = CollectionSettings::load_or_create(ws, collection)?;
        settings.default_environment = chosen.clone();
        settings.save(ws, collection)?;
    }
    Ok(chosen)
}

/// `added` was just made in `collection`: when it is the only environment, it is the default from now on. A collection
/// that had others keeps what it has, also without a default.
pub fn default_to_first_environment(ws: &Workspace, collection: &str, added: &str) -> Result<()> {
    if CollectionEnvironments::open(ws, collection)?.list()?.len() == 1 {
        ensure_default_environment(ws, collection, Some(added))?;
    }
    Ok(())
}

/// `removed` is gone: a default that names it names nothing any more.
pub(crate) fn forget_default(ws: &Workspace, collection: &str, removed: &str) -> Result<()> {
    let is_default = |settings: &CollectionSettings| settings.default_environment.as_deref().is_some_and(|name| same_name(name, removed));
    if is_default(&CollectionSettings::load_or_create(ws, collection)?) {
        CollectionSettings::update(ws, collection, |settings| settings.default_environment = None)?;
    }
    Ok(())
}

/// What a panel that shows `collection` for the first time goes on with, whatever becomes the default later: the
/// default, or "" for "No environment". `None` while there is no environment to choose from, or an error when that
/// cannot be told: then nothing is remembered.
pub fn first_choice(ws: &Workspace, collection: &str) -> Result<Option<String>> {
    let store = CollectionEnvironments::open(ws, collection)?;
    if store.list()?.is_empty() {
        return Ok(None);
    }
    let default = CollectionSettings::load_or_create(ws, collection)?.default_environment;
    let found = default.map(|name| store.find(&name)).transpose()?.flatten();
    Ok(Some(found.unwrap_or_default()))
}