//! The cookies of a collection, one jar per environment, in `<data dir>/vault/<id>.cookies`
//! (DPAPI, like the vault beside it), never in the workspace. Values leave this module only for
//! sending, for masking and, one at a time, for the user's own screen.

use crate::app_paths::{now_ms, write_file_atomic};
use crate::collection_settings::is_valid_id;
use crate::cookie_jar_rules::{StoredCookie, accept};
use crate::cookie_session::add_cookie;
use crate::name_match::{fold, is_legacy_key};
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::vault_process_lock::lock_for;
use crate::windows_dpapi_secret::{protect, unprotect};
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static WRITE: Mutex<()> = Mutex::new(());

/// Jars by `name_match::fold` of the environment name; `""` = sent without an environment. No `Debug`: it holds values.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CookieFile {
    environments: BTreeMap<String, Vec<StoredCookie>>,
}

impl CookieFile {
    /// The jar of `environment`, also when an older version wrote its key.
    fn take(&mut self, environment: Option<&str>) -> Vec<StoredCookie> {
        self.environments.remove(&jar_key(environment)).or_else(|| {
            let key = self.environments.keys().find(|key| is_legacy_key(key, environment.unwrap_or_default())).cloned()?;
            self.environments.remove(&key)
        }).unwrap_or_default()
    }

    /// Creates it when missing.
    fn jar_mut(&mut self, environment: Option<&str>) -> &mut Vec<StoredCookie> {
        let jar = self.take(environment);
        self.environments.entry(jar_key(environment)).or_insert(jar)
    }

    pub fn add_values(&self, mask: &mut SecretSet) {
        for cookie in self.environments.values().flatten() {
            add_cookie(mask, &cookie.name, &cookie.value);
        }
    }
}

/// A cookie without its value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CookieInfo {
    pub name: String,
    pub domain: String,
    pub path: String,
    /// Subdomains get it too.
    pub subdomains: bool,
    pub secure: bool,
    pub http_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<u64>,
}

fn file_of(data_dir: &Path, id: &str) -> Result<PathBuf> {
    ensure!(is_valid_id(id), "invalid collection id");
    Ok(data_dir.join("vault").join(format!("{id}.cookies")))
}

pub(crate) fn read_cookies(data_dir: &Path, id: &str) -> Result<CookieFile> {
    let blob = match std::fs::read(file_of(data_dir, id)?) {
        Ok(blob) => blob,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(CookieFile::default()),
        Err(error) => return Err(error).context("cannot read the cookies"),
    };
    decoded(&blob)
}

fn decoded(blob: &[u8]) -> Result<CookieFile> {
    let plain = unprotect(blob).context("cannot decrypt the cookies")?;
    // The parser message could quote a value, so it is dropped.
    serde_json::from_slice(&plain).map_err(|_| anyhow!("the cookie file is damaged"))
}

/// See `secret_vault::is_vault_unreadable`. A collection opens only when it can read both files.
pub(crate) fn are_cookies_unreadable(data_dir: &Path, id: &str) -> Result<bool> {
    match std::fs::read(file_of(data_dir, id)?) {
        Ok(blob) => Ok(decoded(&blob).is_err()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("cannot read the cookies"),
    }
}

/// Renamed, never deleted, as `secret_vault::set_unreadable_vault_aside` does it with the vault.
pub(crate) fn set_unreadable_cookies_aside(data_dir: &Path, id: &str) -> Result<()> {
    let path = file_of(data_dir, id)?;
    let _guard = lock_for(&path, &WRITE)?;
    if are_cookies_unreadable(data_dir, id)? {
        std::fs::rename(&path, path.with_extension(format!("cookies-unreadable-{}", now_ms()))).context("cannot put the unreadable cookies aside")?;
    }
    Ok(())
}

pub(crate) fn remove_cookies(data_dir: &Path, id: &str) -> Result<()> {
    match std::fs::remove_file(file_of(data_dir, id)?) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error).context("cannot delete the cookies"),
        _ => Ok(()),
    }
}

pub struct CookieJarStore {
    data_dir: PathBuf,
    id: String,
}

/// Whether a cookie of `domain` is meant by `wanted`, as somebody wrote it.
pub(crate) fn is_of_domain(wanted: &str, domain: &str) -> bool {
    wanted.trim_start_matches('.').eq_ignore_ascii_case(domain)
}

fn jar_key(environment: Option<&str>) -> String {
    fold(environment.unwrap_or_default())
}

impl CookieJarStore {
    pub fn open(ws: &Workspace, collection: &str) -> Result<Self> {
        Ok(Self::of(ws.data_dir(), TrustedCollection::open(ws, collection)?.id()))
    }

    pub(crate) fn of(data_dir: &Path, id: &str) -> Self {
        Self { data_dir: data_dir.to_path_buf(), id: id.to_string() }
    }

    pub(crate) fn jar(&self, environment: Option<&str>) -> Result<Vec<StoredCookie>> {
        Ok(read_cookies(&self.data_dir, &self.id)?.take(environment))
    }

    fn update(&self, edit: impl FnOnce(&mut CookieFile)) -> Result<()> {
        let path = file_of(&self.data_dir, &self.id)?;
        let _guard = lock_for(&path, &WRITE)?;
        let before = read_cookies(&self.data_dir, &self.id)?;
        let mut file = before.clone();
        edit(&mut file);
        file.environments.retain(|_, jar| !jar.is_empty());
        if file == before {
            return Ok(());
        }
        let blob = protect(&serde_json::to_vec(&file)?).context("cannot encrypt the cookies")?;
        write_file_atomic(&path, &blob).context("cannot write the cookies")?;
        bump_change_counter();
        Ok(())
    }

    /// `Set-Cookie` headers in the order they came, each with the URL that sent it.
    pub(crate) fn store(&self, environment: Option<&str>, received: &[(Url, String)]) -> Result<()> {
        if received.is_empty() {
            return Ok(());
        }
        let now = now_ms();
        self.update(|file| {
            let jar = file.jar_mut(environment);
            for cookie in received.iter().filter_map(|(url, header)| StoredCookie::from_header(header, url, now)) {
                accept(jar, cookie, now);
            }
        })
    }

    /// By domain, then name; expired ones are left out.
    pub fn list(&self, environment: Option<&str>) -> Result<Vec<CookieInfo>> {
        let now = now_ms();
        let mut list: Vec<CookieInfo> = self
            .jar(environment)?
            .into_iter()
            .filter(|c| !c.expired(now))
            .map(|c| CookieInfo { name: c.name, domain: c.domain, path: c.path, subdomains: !c.host_only, secure: c.secure, http_only: c.http_only, expires_ms: c.expires_ms })
            .collect();
        list.sort_by(|a, b| (&a.domain, &a.name, &a.path).cmp(&(&b.domain, &b.name, &b.path)));
        Ok(list)
    }

    /// For the user's screen, after they asked for it. No tool calls this.
    pub fn reveal(&self, environment: Option<&str>, cookie: &CookieInfo) -> Result<Option<String>> {
        Ok(self.jar(environment)?.into_iter().find(|c| c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path).map(|c| c.value))
    }

    pub fn delete(&self, environment: Option<&str>, cookie: &CookieInfo) -> Result<()> {
        self.remove_where(environment, |c| c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path).map(drop)
    }

    /// Removes the cookies of one environment, optionally only those of `domain`; returns how many.
    pub fn clear(&self, environment: Option<&str>, domain: Option<&str>) -> Result<usize> {
        self.clear_named(environment, domain, None)
    }

    /// `clear`, of the cookies called `name` when one is given.
    pub(crate) fn clear_named(&self, environment: Option<&str>, domain: Option<&str>, name: Option<&str>) -> Result<usize> {
        self.remove_where(environment, |c| domain.is_none_or(|d| is_of_domain(d, &c.domain)) && name.is_none_or(|name| name == c.name))
    }

    fn remove_where(&self, environment: Option<&str>, gone: impl Fn(&StoredCookie) -> bool) -> Result<usize> {
        let mut removed = 0;
        self.update(|file| {
            let jar = file.jar_mut(environment);
            let before = jar.len();
            jar.retain(|c| !gone(c));
            removed = before - jar.len();
        })?;
        Ok(removed)
    }

    /// The jar follows a renamed environment.
    pub(crate) fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.update(|file| {
            let jar = file.take(Some(from));
            *file.jar_mut(Some(to)) = jar;
        })
    }
}
