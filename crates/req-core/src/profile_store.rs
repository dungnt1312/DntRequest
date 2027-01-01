//! `profiles.json` on the disk, shared by the processes of all profiles: read again before every change, under a named
//! mutex, and replaced in one step. It is made with the first profile and goes with the last, so whoever uses none has
//! the files of before.

use crate::app_paths::{now_ms, write_file_atomic};
use crate::data_root::{AppDirs, DataRoot, RootKind};
use crate::named_mutex::ProcessTurn;
use crate::profile_registry::{Profile, ProfileColor, ProfileKey, ProfileRegistry};
use anyhow::{Context, Result, anyhow, bail};
use std::io::{ErrorKind, Read};
use std::path::PathBuf;
use std::time::Duration;

/// The port of the default profile's MCP server; those of the others follow.
pub const DEFAULT_MCP_PORT: u16 = 47821;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const WAIT: Duration = Duration::from_secs(10);

/// What the app may offer, and what the user should know about the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub registry: ProfileRegistry,
    pub problem: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ProfileStore {
    dirs: AppDirs,
}

impl ProfileStore {
    pub fn new(dirs: AppDirs) -> Self {
        Self { dirs }
    }

    pub fn of_user() -> Self {
        Self::new(AppDirs::of_user())
    }

    pub fn dirs(&self) -> &AppDirs {
        &self.dirs
    }

    pub fn file(&self) -> PathBuf {
        self.dirs.default_root().join("profiles.json")
    }

    /// `None`: there is no file.
    fn read(&self) -> Result<Option<ProfileRegistry>> {
        let file = match std::fs::File::open(self.file()) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            bail!("it is too large");
        }
        ProfileRegistry::parse(&bytes).map(Some)
    }

    /// Never guesses profiles from folders it finds: without a readable list there is only Default, and a note.
    pub fn load(&self) -> Listing {
        match self.read() {
            Ok(Some(registry)) => {
                let ignored = registry.ignored.len();
                let problem = (ignored > 0).then(|| format!("Not shown, because they are not valid: {ignored} entries of {}.", self.file().display()));
                Listing { registry, problem }
            }
            Ok(None) => {
                let left = std::fs::read_dir(self.dirs.profiles_dir()).is_ok_and(|mut dir| dir.next().is_some());
                let problem = left.then(|| format!("The list of profiles ({}) is missing, so only Default is shown. The data of other profiles is still in {}.", self.file().display(), self.dirs.profiles_dir().display()));
                Listing { registry: ProfileRegistry::default(), problem }
            }
            Err(error) => Listing { registry: ProfileRegistry::default(), problem: Some(format!("The list of profiles ({}) cannot be read, so only Default is shown: {error:#}.", self.file().display())) },
        }
    }

    pub fn find(&self, asked: &str) -> Option<ProfileKey> {
        self.load().registry.find(asked)
    }

    /// The root of a listed profile, checked before anybody opens it.
    pub fn checked_root(&self, key: &ProfileKey) -> Result<DataRoot> {
        let ProfileKey::Other(id) = key else { return Ok(DataRoot { dir: self.dirs.default_root(), kind: RootKind::Default }) };
        let folder = self.load().registry.profile(id).context("This profile is no longer in the list.")?.folder.clone();
        Ok(DataRoot { dir: self.dirs.checked_profile_root(id)?, kind: RootKind::Profile { id: id.clone(), folder } })
    }

    /// Reads, edits and writes as one step among all processes. A file that cannot be read stays as it is.
    pub(crate) fn change<T>(&self, edit: impl FnOnce(&mut ProfileRegistry) -> Result<T>) -> Result<T> {
        let _turn = ProcessTurn::wait(&self.dirs.object_name("ProfileList"), WAIT).context("The list of profiles is in use by another DntRequest window.")?;
        let before = self.read().map_err(|error| anyhow!("The list of profiles cannot be read and was not changed: {error:#}."))?;
        let mut registry = before.clone().unwrap_or_default();
        let result = edit(&mut registry)?;
        let file = self.file();
        if registry.is_empty() {
            if before.is_some() {
                std::fs::remove_file(&file).context("Couldn't remove the list of profiles.")?;
            }
        } else if before.as_ref() != Some(&registry) {
            std::fs::create_dir_all(self.dirs.default_root())?;
            write_file_atomic(&file, &serde_json::to_vec_pretty(&registry.to_json())?).context("Couldn't save the list of profiles.")?;
        }
        Ok(result)
    }

    /// `port_is_free` is asked about ports no profile of the list has.
    pub fn create(&self, name: &str, color: ProfileColor, port_is_free: &dyn Fn(u16) -> bool) -> Result<Profile> {
        self.change(|registry| {
            let port = (DEFAULT_MCP_PORT + 1..DEFAULT_MCP_PORT + 500).find(|port| registry.owner_of_port(*port).is_none() && port_is_free(*port));
            let profile = registry.add(name, color, now_ms(), port)?;
            // Says so when the place of the profiles is a link, before anything is made there.
            let root = self.dirs.checked_profile_root(&profile.id)?;
            std::fs::create_dir_all(&root).with_context(|| format!("Couldn't create {}.", root.display()))?;
            Ok(profile)
        })
    }

    /// Name and colour; of Default only the colour.
    pub fn edit(&self, key: &ProfileKey, name: &str, color: ProfileColor) -> Result<()> {
        self.change(|registry| {
            match key {
                ProfileKey::Default => registry.default.color = color,
                ProfileKey::Other(id) => {
                    let name = registry.free_name(name, Some(id))?;
                    let profile = registry.profile_mut(id)?;
                    (profile.name, profile.color) = (name, color);
                }
            }
            Ok(())
        })
    }

    /// The profile was opened, with this port in its settings.
    pub fn note_start(&self, key: &ProfileKey, now_ms: u64, mcp_port: Option<u16>) -> Result<()> {
        self.change(|registry| {
            let (last_used, port) = match key {
                ProfileKey::Default => (&mut registry.default.last_used_ms, &mut registry.default.mcp_port),
                ProfileKey::Other(id) => registry.profile_mut(id).map(|p| (&mut p.last_used_ms, &mut p.mcp_port))?,
            };
            *last_used = now_ms;
            *port = mcp_port.or(*port);
            Ok(())
        })
    }

    pub fn note_port(&self, key: &ProfileKey, mcp_port: u16) -> Result<()> {
        self.change(|registry| {
            match key {
                ProfileKey::Default => registry.default.mcp_port = Some(mcp_port),
                ProfileKey::Other(id) => registry.profile_mut(id)?.mcp_port = Some(mcp_port),
            }
            Ok(())
        })
    }
}
