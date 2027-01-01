//! Self-update, part 1: is there a newer release? Asks GitHub's release list, takes the highest version among them,
//! compares it with the running one (`v` prefix optional) and picks the `*-portable.exe` asset
//! (`DntRequest-vX.Y.Z-portable.exe`) plus its `.sha256`.
//! The list and not `releases/latest`: that one leaves out pre-releases, and every version before 1.0 is one.
//! Whether to ask is decided in `app_update_state`, which addresses count in `app_update_source`. Installing is
//! `app_update_install`. The release text is never read.

use crate::app_update_http::{api_client, read_limited};
use crate::app_update_source::{UpdateServers, release_page_url};
use crate::app_update_state::CheckRequest;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::time::Duration;

/// Limits on what GitHub may answer or announce.
pub const MAX_RELEASE_LIST_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_EXE_BYTES: u64 = 300 * 1024 * 1024;
/// Connecting, waiting and reading the release list together.
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// `major.minor.patch` of a tag like `v1.2.3` / `1.2.3` (a `-pre` / `+build` suffix is ignored).
pub fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let core = tag.trim().trim_start_matches(['v', 'V']);
    let core = core.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The tag carries a pre-release suffix (`v0.3.0-rc.1`): never offered to users, because versions are
/// compared without it. Not the same as the "pre-release" mark of a GitHub release, see [`offers_marked_pre_releases`].
pub fn is_prerelease(tag: &str) -> bool {
    tag.trim().trim_start_matches(['v', 'V']).split('+').next().is_some_and(|core| core.contains('-'))
}

/// `remote` is a strictly newer version than `current`; an unparsable tag is never newer.
pub fn is_newer(remote: &str, current: &str) -> bool {
    matches!((parse_version(remote), parse_version(current)), (Some(r), Some(c)) if r > c)
}

/// Whether releases marked "pre-release" on GitHub are offered to somebody running `current`. Before 1.0 every
/// version is a test version, so yes; from 1.0 on only full releases are.
pub fn offers_marked_pre_releases(current: &str) -> bool {
    parse_version(current).is_some_and(|(major, _, _)| major == 0)
}

/// The release with the highest version that `current` may be offered; the list is ordered by date, not by version.
pub fn newest_release<'a>(releases: &'a [GhRelease], current: &str) -> Option<&'a GhRelease> {
    let offered = |r: &&GhRelease| !r.draft && !is_prerelease(&r.tag_name) && (!r.prerelease || offers_marked_pre_releases(current));
    releases.iter().filter(offered).filter_map(|r| Some((parse_version(&r.tag_name)?, r))).max_by_key(|(version, _)| *version).map(|(_, r)| r)
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhRelease {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    /// Marked "pre-release" by the publisher.
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

/// A newer release that can be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    /// The repository it comes from, `owner/repo`.
    pub source: String,
    /// Version without the `v`, e.g. `0.3.0`.
    pub version: String,
    /// Release page, built from the source and the tag.
    pub notes_url: String,
    pub exe_name: String,
    pub exe_url: String,
    pub exe_size: u64,
    pub sha256_url: String,
}

/// The portable exe asset and its `<name>.sha256`; `None` when either is missing, named twice, not at its address in
/// this release of `source`, or of a size that cannot be right.
pub fn pick_portable(servers: &UpdateServers, source: &str, release: &GhRelease) -> Option<UpdateInfo> {
    let only = |matches: &dyn Fn(&str) -> bool| {
        let mut found = release.assets.iter().filter(|a| matches(&a.name));
        found.next().filter(|_| found.next().is_none())
    };
    let exe = only(&|name| name.ends_with("-portable.exe"))?;
    let sha = only(&|name| name.strip_suffix(".sha256") == Some(exe.name.as_str()))?;
    let trusted = |asset: &GhAsset| servers.is_asset_url(&asset.browser_download_url, source, &release.tag_name, &asset.name);
    if !trusted(exe) || !trusted(sha) || !(1..=MAX_EXE_BYTES).contains(&exe.size) {
        return None;
    }
    Some(UpdateInfo {
        source: source.to_owned(),
        version: version_text(&release.tag_name)?,
        notes_url: release_page_url(source, &release.tag_name)?,
        exe_name: exe.name.clone(),
        exe_url: exe.browser_download_url.clone(),
        exe_size: exe.size,
        sha256_url: sha.browser_download_url.clone(),
    })
}

fn version_text(tag: &str) -> Option<String> {
    parse_version(tag).map(|(major, minor, patch)| format!("{major}.{minor}.{patch}"))
}

/// Result of comparing the newest release with the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate,
    Available(UpdateInfo),
    /// A newer release exists but has no portable exe + `.sha256` that [`pick_portable`] accepts.
    NotInstallable { version: String, notes_url: String },
}

/// Tags with a pre-release suffix are skipped (treated as up to date).
pub fn check_release(servers: &UpdateServers, source: &str, release: &GhRelease, current: &str) -> UpdateCheck {
    if is_prerelease(&release.tag_name) || !is_newer(&release.tag_name, current) {
        return UpdateCheck::UpToDate;
    }
    match pick_portable(servers, source, release) {
        Some(info) => UpdateCheck::Available(info),
        None => UpdateCheck::NotInstallable {
            version: version_text(&release.tag_name).unwrap_or_default(),
            notes_url: release_page_url(source, &release.tag_name).unwrap_or_default(),
        },
    }
}

/// What the release list answered.
pub enum Fetched {
    /// 304 to our `If-None-Match`: same list as when the ETag was stored (costs no API quota).
    NotModified,
    Modified { releases: Vec<GhRelease>, etag: Option<String> },
}

/// The newest releases of the source in `request`.
pub fn fetch_releases(servers: &UpdateServers, request: &CheckRequest) -> Result<Fetched> {
    let url = servers.releases_url(request.source()).context("no update source is set")?;
    let mut http = api_client(servers)?.get(url).header("Accept", "application/vnd.github+json").timeout(CHECK_TIMEOUT);
    if let Some(etag) = request.etag() {
        http = http.header(reqwest::header::IF_NONE_MATCH, etag);
    }
    let response = http.send().context("couldn't connect to GitHub")?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(Fetched::NotModified);
    }
    anyhow::ensure!(!status.is_redirection(), "the repository was renamed or moved, enter its new name");
    anyhow::ensure!(status.is_success(), "GitHub returned HTTP {status}");
    let etag = response.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body = read_limited(response, MAX_RELEASE_LIST_BYTES).context("couldn't read the release list")?;
    let releases = serde_json::from_slice(&body).context("the release list has an invalid format")?;
    Ok(Fetched::Modified { releases, etag })
}

/// Fetches the release list and compares it with `current`; returns the ETag to store for next time. It is
/// kept only while the answer is `UpToDate`: a 304 must never hide a newer release the user has
/// not installed yet.
pub fn check_for_update(servers: &UpdateServers, request: &CheckRequest, current: &str) -> Result<(UpdateCheck, Option<String>)> {
    Ok(match fetch_releases(servers, request)? {
        Fetched::NotModified => (UpdateCheck::UpToDate, request.etag().map(str::to_owned)),
        Fetched::Modified { releases, etag } => {
            let check = newest_release(&releases, current).map_or(UpdateCheck::UpToDate, |release| check_release(servers, request.source(), release, current));
            let keep = matches!(check, UpdateCheck::UpToDate).then_some(etag).flatten();
            (check, keep)
        }
    })
}
