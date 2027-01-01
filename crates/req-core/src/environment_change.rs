//! Changes of whole environments an agent makes, as part of `chat_change`: another name, another default one, one that
//! is deleted. Deleting has no trash, so what is needed to take it back is kept in memory until the app ends.

use crate::captured_values::{Keeper, Place, keep_fields_of_removed};
use crate::collection_environment_store::{CollectionEnvironments, ENVIRONMENT_NOT_FOUND};
use crate::collection_settings::CollectionSettings;
use crate::default_environment_choice::forget_default;
use crate::environment_moves::note_environment_move;
use crate::environment_rename::rename_environment;
use crate::name_match::same_name;
use crate::secret_mask::SecretSet;
use crate::secret_vault::TrustedEnvironment;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, ensure};

#[derive(Clone)]
pub enum EnvironmentChange {
    Rename { collection: String, from: String, to: String },
    /// `None` in `before` = the collection had no default.
    Default { collection: String, before: Option<String>, after: String },
    Delete { collection: String, name: String, kept: Option<DeletedEnvironment> },
}

/// Holds secret values, so it deliberately has no `Debug`.
#[derive(Clone)]
pub struct DeletedEnvironment {
    file: String,
    trusted: TrustedEnvironment,
    was_default: bool,
}

pub(crate) fn default_of(ws: &Workspace, collection: &str) -> Result<Option<String>> {
    Ok(CollectionSettings::load_or_create(ws, collection)?.default_environment)
}

fn set_default(ws: &Workspace, collection: &str, name: Option<String>) -> Result<()> {
    CollectionSettings::update(ws, collection, |settings| settings.default_environment = name)
}

fn is_there(ws: &Workspace, collection: &str, name: &str) -> Result<bool> {
    let store = CollectionEnvironments::open(ws, collection)?;
    Ok(store.find(name)?.is_some() || store.trusted.current()?.has_environment(name))
}

/// Everything that was secret in it stays hidden: a server may still know it, and only the user ends the hiding of a
/// response field.
fn hide_what_was_in(ws: &Workspace, collection: &str, name: &str, trusted: &TrustedEnvironment) -> Result<()> {
    let place = Place { ws, collection: Some(collection), keeper: Keeper::Replaced };
    let mut secrets = SecretSet::default();
    trusted.add_secrets(&mut secrets);
    secrets.values().for_each(|(name, value)| place.keep_value(name, value));
    for cookie in CollectionEnvironments::open(ws, collection)?.trusted.cookie_jar().jar(Some(name))? {
        place.keep_cookie(&cookie.name, &cookie.value);
    }
    Ok(())
}

fn delete(ws: &Workspace, collection: &str, name: &str) -> Result<DeletedEnvironment> {
    let store = CollectionEnvironments::open(ws, collection)?;
    let name = store.find(name)?.with_context(|| format!("{ENVIRONMENT_NOT_FOUND}: {name}"))?;
    let file = std::fs::read_to_string(store.file(&name)).with_context(|| format!("cannot read environment {name}"))?;
    let trusted = store.trusted.current()?.environment(&name);
    ensure!(!trusted.production, "{name} is a production environment; only the user can delete it, in the app");
    let was_default = default_of(ws, collection)?.is_some_and(|default| same_name(&default, &name));
    hide_what_was_in(ws, collection, &name, &trusted)?;
    store.delete(&name)?;
    keep_fields_of_removed(ws, collection, &trusted.secrets.keys().cloned().collect::<Vec<_>>())?;
    forget_default(ws, collection, &name)?;
    note_environment_move(ws, collection, &name, None);
    Ok(DeletedEnvironment { file, trusted, was_default })
}

/// The user takes it back: with its variables and who may send with it, without its cookies.
fn restore(ws: &Workspace, collection: &str, name: &str, kept: &DeletedEnvironment) -> Result<()> {
    let store = CollectionEnvironments::open(ws, collection)?;
    let _guard = store.lock()?;
    store.trusted.update(|data| *data.environment_mut(name) = kept.trusted.clone())?;
    let file = store.file(name);
    file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| crate::app_paths::write_file_atomic(&file, kept.file.as_bytes())).with_context(|| format!("cannot restore environment {name}"))?;
    if kept.was_default && default_of(ws, collection)?.is_none() {
        set_default(ws, collection, Some(name.to_string()))?;
    }
    bump_change_counter();
    Ok(())
}

impl EnvironmentChange {
    pub(crate) fn collection(&self) -> &str {
        match self {
            Self::Rename { collection, .. } | Self::Default { collection, .. } | Self::Delete { collection, .. } => collection,
        }
    }

    /// See `Change::keys`. Panels and checks name an environment.
    pub(crate) fn keys(&self) -> Vec<String> {
        let of = |name: &str| format!("{}/environments/{name}", self.collection());
        let dashboards = || format!("{}/dashboards", self.collection());
        match self {
            Self::Rename { from, to, .. } => vec![of(from), of(to), dashboards()],
            Self::Default { collection, after, .. } => vec![of(after), format!("{collection}/environments/ default")],
            Self::Delete { name, .. } => vec![of(name), dashboards()],
        }
    }

    pub(crate) fn check_revertible(&self, ws: &Workspace) -> Result<()> {
        match self {
            Self::Rename { collection, from, to } => {
                ensure!(CollectionEnvironments::open(ws, collection)?.find(to)?.is_some(), "environment {to} of {collection} is not there any more");
                ensure!(same_name(from, to) || !is_there(ws, collection, from)?, "there is another environment {from} in {collection} now");
            }
            Self::Default { collection, after, .. } => ensure!(default_of(ws, collection)?.as_ref() == Some(after), "the default environment of {collection} was changed since"),
            Self::Delete { collection, name, .. } => ensure!(!is_there(ws, collection, name)?, "there is another environment {name} in {collection} now"),
        }
        Ok(())
    }

    pub(crate) fn apply(&mut self, ws: &Workspace) -> Result<()> {
        match self {
            Self::Rename { collection, from, to } => {
                // The vault may still have the secrets of one whose file is gone: they would be lost.
                ensure!(same_name(from, to) || !is_there(ws, collection, to)?, "environment already exists: {to}");
                rename_environment(ws, collection, from, to)
            }
            Self::Default { collection, before, after } => {
                let found = CollectionEnvironments::open(ws, collection)?.find(after)?;
                ensure!(found.is_some(), "{ENVIRONMENT_NOT_FOUND}: {after}");
                *before = default_of(ws, collection)?;
                set_default(ws, collection, found)
            }
            Self::Delete { collection, name, kept } => {
                *kept = Some(delete(ws, collection, name)?);
                Ok(())
            }
        }
    }

    pub(crate) fn revert(&self, ws: &Workspace) -> Result<()> {
        match self {
            Self::Rename { collection, from, to } => rename_environment(ws, collection, to, from),
            Self::Default { collection, before, .. } => set_default(ws, collection, before.clone()),
            Self::Delete { collection, name, kept } => restore(ws, collection, name, kept.as_ref().with_context(|| format!("environment {name} was not deleted"))?),
        }
    }
}
