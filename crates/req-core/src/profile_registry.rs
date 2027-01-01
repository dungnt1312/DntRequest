//! The list of profiles as `profiles.json` holds it. Whoever can write that file may have written anything: every entry is
//! checked, and one that is not right is not offered (but kept, so that a typing error loses nothing). It names no path:
//! the root of a profile follows from its id.

use crate::profile_name::{DEFAULT_NAME, clean_name, free_slug, is_reserved, is_slug, same_name};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const MAX_PROFILES: usize = 20;
const ID_LEN: usize = 12;
const ID_LETTERS: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// Made by the app and the name of a folder: twelve lower-case letters and digits, nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProfileId(String);

impl ProfileId {
    pub fn parse(text: &str) -> Option<Self> {
        (text.len() == ID_LEN && text.bytes().all(|c| ID_LETTERS.contains(&c))).then(|| Self(text.into()))
    }

    fn random() -> Result<Self> {
        let mut bytes = [0u8; ID_LEN];
        getrandom::getrandom(&mut bytes).map_err(|error| anyhow::anyhow!("no random numbers: {error}"))?;
        Ok(Self(bytes.iter().map(|b| ID_LETTERS[*b as usize % ID_LETTERS.len()] as char).collect()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Which profile is meant.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ProfileKey {
    Default,
    Other(ProfileId),
}

impl ProfileKey {
    /// For `--profile`.
    pub fn as_str(&self) -> &str {
        match self {
            ProfileKey::Default => "default",
            ProfileKey::Other(id) => id.as_str(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileColor {
    #[default]
    Grey,
    Teal,
    Sky,
    Lime,
    Sand,
    Rose,
    Orchid,
    Mint,
}

impl ProfileColor {
    pub const ALL: [ProfileColor; 8] = [Self::Grey, Self::Teal, Self::Sky, Self::Lime, Self::Sand, Self::Rose, Self::Orchid, Self::Mint];

    pub fn label(self) -> &'static str {
        match self {
            Self::Grey => "Grey",
            Self::Teal => "Teal",
            Self::Sky => "Sky",
            Self::Lime => "Lime",
            Self::Sand => "Sand",
            Self::Rose => "Rose",
            Self::Orchid => "Orchid",
            Self::Mint => "Mint",
        }
    }

    /// An unknown one is no reason to leave a profile out.
    fn read(value: &Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub color: ProfileColor,
    /// Slug of the first name: its folder for collections and the name of its MCP server. A rename leaves it alone.
    pub folder: String,
    pub created_ms: u64,
    pub last_used_ms: u64,
    /// Repeats the port in the settings of the profile, which no other one may read.
    pub mcp_port: Option<u16>,
}

impl Profile {
    fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key)?.as_str();
        let name = text("name")?;
        // Only what the app itself would have written.
        let clean = clean_name(name).ok().filter(|clean| clean == name && !is_reserved(name))?;
        Some(Self {
            id: ProfileId::parse(text("id")?)?,
            name: clean,
            color: ProfileColor::read(&value["color"]),
            folder: text("folder").filter(|folder| is_slug(folder))?.into(),
            created_ms: value["created_ms"].as_u64().unwrap_or(0),
            last_used_ms: value["last_used_ms"].as_u64().unwrap_or(0),
            mcp_port: read_port(value),
        })
    }

    fn to_value(&self) -> Value {
        json!({"id": self.id.0, "name": self.name, "color": self.color, "folder": self.folder, "created_ms": self.created_ms, "last_used_ms": self.last_used_ms, "mcp_port": self.mcp_port})
    }
}

fn read_port(value: &Value) -> Option<u16> {
    value["mcp_port"].as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port >= 1024)
}

/// What is remembered about the default profile. Its name is fixed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DefaultProfile {
    pub color: ProfileColor,
    pub last_used_ms: u64,
    pub mcp_port: Option<u16>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileRegistry {
    pub default: DefaultProfile,
    /// In the order they were made.
    pub profiles: Vec<Profile>,
    /// Entries that are not right, as they stand in the file.
    pub ignored: Vec<Value>,
}

impl ProfileRegistry {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let file: Value = serde_json::from_slice(bytes).context("not JSON")?;
        let entries = file.get("profiles").and_then(Value::as_array).context("no list of profiles in it")?;
        let default = &file["default"];
        let default = DefaultProfile { color: ProfileColor::read(&default["color"]), last_used_ms: default["last_used_ms"].as_u64().unwrap_or(0), mcp_port: read_port(default) };
        let mut registry = Self { default, ..Self::default() };
        for entry in entries {
            match Profile::read(entry).filter(|new| registry.profiles.len() < MAX_PROFILES && !registry.has_double(new)) {
                Some(profile) => registry.profiles.push(profile),
                None => registry.ignored.push(entry.clone()),
            }
        }
        Ok(registry)
    }

    pub fn to_json(&self) -> Value {
        let default = json!({"color": self.default.color, "last_used_ms": self.default.last_used_ms, "mcp_port": self.default.mcp_port});
        let profiles: Vec<Value> = self.profiles.iter().map(Profile::to_value).chain(self.ignored.iter().cloned()).collect();
        json!({"version": 1, "default": default, "profiles": profiles})
    }

    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty() && self.ignored.is_empty()
    }

    fn has_double(&self, new: &Profile) -> bool {
        self.profiles.iter().any(|p| p.id == new.id || same_name(&p.name, &new.name) || p.folder == new.folder || same_name(&new.name, &p.id.0) || same_name(&p.name, &new.id.0))
    }

    pub fn profile(&self, id: &ProfileId) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.id == *id)
    }

    pub(crate) fn profile_mut(&mut self, id: &ProfileId) -> Result<&mut Profile> {
        self.profiles.iter_mut().find(|profile| profile.id == *id).context("This profile is no longer in the list.")
    }

    /// By id first, then by name in any case.
    pub fn find(&self, asked: &str) -> Option<ProfileKey> {
        if same_name(asked, DEFAULT_NAME) {
            return Some(ProfileKey::Default);
        }
        let found = self.profiles.iter().find(|p| p.id.0 == asked).or_else(|| self.profiles.iter().find(|p| same_name(&p.name, asked)));
        found.map(|profile| ProfileKey::Other(profile.id.clone()))
    }

    /// Default first.
    pub fn keys(&self) -> Vec<ProfileKey> {
        std::iter::once(ProfileKey::Default).chain(self.profiles.iter().map(|p| ProfileKey::Other(p.id.clone()))).collect()
    }

    pub fn name_of(&self, key: &ProfileKey) -> Option<&str> {
        match key {
            ProfileKey::Default => Some(DEFAULT_NAME),
            ProfileKey::Other(id) => self.profile(id).map(|profile| profile.name.as_str()),
        }
    }

    pub fn color_of(&self, key: &ProfileKey) -> ProfileColor {
        match key {
            ProfileKey::Default => self.default.color,
            ProfileKey::Other(id) => self.profile(id).map(|profile| profile.color).unwrap_or_default(),
        }
    }

    pub fn last_used_ms(&self, key: &ProfileKey) -> u64 {
        match key {
            ProfileKey::Default => self.default.last_used_ms,
            ProfileKey::Other(id) => self.profile(id).map_or(0, |profile| profile.last_used_ms),
        }
    }

    pub fn last_used(&self) -> ProfileKey {
        let newest = self.profiles.iter().max_by_key(|profile| profile.last_used_ms).filter(|profile| profile.last_used_ms > self.default.last_used_ms);
        newest.map_or(ProfileKey::Default, |profile| ProfileKey::Other(profile.id.clone()))
    }

    /// Whose settings say this port, as far as the list knows.
    pub fn owner_of_port(&self, port: u16) -> Option<ProfileKey> {
        let other = self.profiles.iter().find(|profile| profile.mcp_port == Some(port)).map(|profile| ProfileKey::Other(profile.id.clone()));
        other.or_else(|| (self.default.mcp_port == Some(port)).then_some(ProfileKey::Default))
    }

    /// `except`: the profile that is being renamed.
    pub(crate) fn free_name(&self, typed: &str, except: Option<&ProfileId>) -> Result<String> {
        let name = clean_name(typed)?;
        let taken = is_reserved(&name) || self.profiles.iter().any(|p| (Some(&p.id) != except && same_name(&p.name, &name)) || same_name(&p.id.0, &name));
        ensure!(!taken, "There is already a profile called \"{name}\".");
        Ok(name)
    }

    pub(crate) fn add(&mut self, typed: &str, color: ProfileColor, now_ms: u64, mcp_port: Option<u16>) -> Result<Profile> {
        ensure!(self.profiles.len() < MAX_PROFILES, "There can be at most {MAX_PROFILES} profiles.");
        let name = self.free_name(typed, None)?;
        // An entry that is not offered still has its folder.
        let written = |key: &str, text: &str| self.ignored.iter().any(|entry| entry[key].as_str() == Some(text));
        let folder = free_slug(&name, |slug| self.profiles.iter().any(|p| p.folder == slug) || written("folder", slug));
        let id = loop {
            let id = ProfileId::random()?;
            if self.find(&id.0).is_none() && !written("id", &id.0) && !same_name(&id.0, &name) {
                break id;
            }
        };
        let profile = Profile { id, name, color, folder, created_ms: now_ms, last_used_ms: 0, mcp_port };
        self.profiles.push(profile.clone());
        Ok(profile)
    }
}
