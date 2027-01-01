//! What the window knows of profiles, as a GPUI global: its own, the list, and which are open. Other processes change both,
//! so it looks again every two seconds. A window on a custom folder knows none and never reads the list.

use crate::ui_prefs::UiPrefs;
use gpui_kit::*;
use req_core::app_paths::{documents_dir, now_ms};
use req_core::data_root::{DataRoot, RootKind};
use req_core::error_log::note_error;
use req_core::profile_name::CUSTOM_FOLDER_NAME;
use req_core::profile_registry::{ProfileColor, ProfileKey};
use req_core::profile_store::{DEFAULT_MCP_PORT, Listing, ProfileStore};
use std::path::PathBuf;
use std::time::Duration;

const LOOK_AGAIN: Duration = Duration::from_secs(2);

pub struct Profiles {
    root: DataRoot,
    /// `None` on a custom folder.
    pub own: Option<ProfileKey>,
    pub store: ProfileStore,
    pub listing: Listing,
    /// Those with a window, this one included.
    pub open: Vec<ProfileKey>,
}

impl Global for Profiles {}

fn look(store: &ProfileStore) -> (Listing, Vec<ProfileKey>) {
    let listing = store.load();
    let open = listing.registry.keys().into_iter().filter(|key| store.dirs().is_open(key)).collect();
    (listing, open)
}

/// Before the first window.
pub fn init(cx: &mut App) {
    let root = DataRoot::current();
    let (store, own) = (ProfileStore::of_user(), root.profile());
    let Some(key) = own.clone() else {
        return cx.set_global(Profiles { root, own, store, listing: Listing::default(), open: Vec::new() });
    };
    // Nothing is written while there is no profile but Default.
    if let Err(error) = store.note_start(&key, now_ms(), UiPrefs::load().mcp_server_port) {
        note_error("couldn't note in the list of profiles that this one was opened", error.as_ref());
    }
    let (listing, open) = look(&store);
    cx.set_global(Profiles { root, own, store, listing, open });
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOK_AGAIN).await;
            cx.update(refresh);
        }
    })
    .detach();
}

/// The settings of this profile have another port for its MCP server now.
pub fn note_port(port: u16, cx: &mut App) {
    let profiles = get(cx);
    let Some(key) = &profiles.own else { return };
    if let Err(error) = profiles.store.note_port(key, port) {
        note_error("couldn't note the port of this profile in the list", error.as_ref());
    }
}

/// Looks now; the windows are drawn again only when something is different.
pub fn refresh(cx: &mut App) {
    let profiles = cx.global::<Profiles>();
    if profiles.own.is_none() {
        return;
    }
    let (listing, open) = look(&profiles.store);
    if (&listing, &open) != (&profiles.listing, &profiles.open) {
        let profiles = cx.global_mut::<Profiles>();
        (profiles.listing, profiles.open) = (listing, open);
        cx.refresh_windows();
    }
}

pub fn get(cx: &App) -> &Profiles {
    cx.global::<Profiles>()
}

impl Profiles {
    pub fn root(&self) -> &DataRoot {
        &self.root
    }

    /// Name and colour for the header and the title. `None` while there is nothing to tell apart.
    pub fn badge(&self) -> Option<(SharedString, ProfileColor)> {
        let Some(key) = &self.own else { return Some((CUSTOM_FOLDER_NAME.into(), ProfileColor::Grey)) };
        let registry = &self.listing.registry;
        (*key != ProfileKey::Default || !registry.profiles.is_empty()).then(|| (self.name_of(key), registry.color_of(key)))
    }

    pub fn name_of(&self, key: &ProfileKey) -> SharedString {
        self.listing.registry.name_of(key).unwrap_or("Deleted profile").to_string().into()
    }

    pub fn is_open(&self, key: &ProfileKey) -> bool {
        self.open.contains(key)
    }

    /// The data folder; `None` for a profile that is gone.
    pub fn folder_of(&self, key: &ProfileKey) -> Option<PathBuf> {
        match key {
            ProfileKey::Default => Some(self.store.dirs().default_root()),
            ProfileKey::Other(id) => self.listing.registry.profile(id).map(|_| self.store.dirs().profile_root(id)),
        }
    }

    /// The name made for files and other programs: plain letters, digits and dashes.
    pub fn slug_of(&self, key: &ProfileKey) -> String {
        match key {
            ProfileKey::Default => "default".into(),
            ProfileKey::Other(id) => self.listing.registry.profile(id).map_or_else(|| id.as_str().to_string(), |profile| profile.folder.clone()),
        }
    }

    /// Where its collections are unless its user picked another folder.
    pub fn collections_of(&self, key: &ProfileKey) -> PathBuf {
        let kind = match key {
            ProfileKey::Default => RootKind::Default,
            ProfileKey::Other(id) => RootKind::Profile { id: id.clone(), folder: self.slug_of(key) },
        };
        DataRoot { dir: PathBuf::new(), kind }.workspace_folder(&documents_dir())
    }

    /// What an agent's settings call the MCP server of this window. Each profile has its own, so that one agent can use several.
    pub fn mcp_server_name(&self) -> String {
        match &self.own {
            Some(key @ ProfileKey::Other(_)) => format!("dntrequest-{}", self.slug_of(key)),
            _ => "dntrequest".into(),
        }
    }

    /// The port of the app's own MCP server when the settings name none.
    pub fn first_mcp_port(&self) -> u16 {
        let given = match &self.own {
            Some(ProfileKey::Other(id)) => self.listing.registry.profile(id).and_then(|profile| profile.mcp_port),
            _ => None,
        };
        given.unwrap_or(DEFAULT_MCP_PORT)
    }
}
