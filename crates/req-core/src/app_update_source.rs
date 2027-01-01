//! Self-update: which repository is asked and which addresses may be used for it. Everything the updater
//! downloads or opens in the browser belongs to the one repository named in Settings; addresses GitHub's answer
//! contains are compared with the ones built here, never used on their own word.

use anyhow::Result;

/// GitHub's limits: user and organisation names have at most 39 characters, repository names 100.
const MAX_OWNER: usize = 39;
const MAX_REPO: usize = 100;

/// Where the download of a release asset may be redirected to. Sources, both looked at on 2026-12-29:
/// - `HEAD https://github.com/<owner>/<repo>/releases/download/...` for BurntSushi/ripgrep, cli/cli and
///   microsoft/PowerToys: one 302 to `release-assets.githubusercontent.com`, which answers 200.
/// - docs.github.com, "Self-hosted runners reference": `release-assets.githubusercontent.com` is "needed for downloading
///   release assets", `objects.githubusercontent.com` for runner updates (which are GitHub releases too).
const DOWNLOAD_ORIGINS: [&str; 2] = ["https://release-assets.githubusercontent.com", "https://objects.githubusercontent.com"];

/// GitHub needs one redirect.
pub const MAX_REDIRECTS: usize = 3;

/// `owner/repo` out of what the user typed (a github.com link will do); empty stays empty = no updates.
pub fn parse_source(text: &str) -> Result<String> {
    let text = text.trim().trim_end_matches('/');
    let text = text.strip_prefix("https://").unwrap_or(text);
    let text = text.strip_prefix("github.com/").unwrap_or(text);
    let text = text.strip_suffix(".git").unwrap_or(text);
    if text.is_empty() {
        return Ok(String::new());
    }
    match text.split_once('/') {
        Some((owner, repo)) if is_owner(owner) && is_repo(repo) => Ok(text.to_string()),
        _ => anyhow::bail!("Not a GitHub repository. Write it as owner/repo."),
    }
}

/// Letters, digits and single hyphens, no hyphen at the start or end.
fn is_owner(name: &str) -> bool {
    name.len() <= MAX_OWNER && name.split('-').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn is_repo(name: &str) -> bool {
    (1..=MAX_REPO).contains(&name.len()) && is_plain_name(name)
}

/// Safe as one piece of a path: letters, digits, `-`, `_`, `.`, and not `.` or `..`.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// The release page of `tag`, or the list of releases when the tag has unusual characters. The only pages the updater
/// opens; the link in GitHub's answer is not used. `None` without a valid source.
pub fn release_page_url(source: &str, tag: &str) -> Option<String> {
    let source = parse_source(source).ok().filter(|s| !s.is_empty())?;
    let list = format!("https://github.com/{source}/releases");
    Some(if is_plain_name(tag) { format!("{list}/tag/{tag}") } else { list })
}

/// The servers of the updater. The app always uses [`UpdateServers::github`].
#[derive(Debug, Clone)]
pub struct UpdateServers {
    api: String,
    web: String,
    download_origins: Vec<String>,
}

impl UpdateServers {
    pub fn github() -> Self {
        Self { api: "https://api.github.com".into(), web: "https://github.com".into(), download_origins: DOWNLOAD_ORIGINS.map(String::from).to_vec() }
    }

    /// Local servers of the tests: `base` stands for GitHub, `download` for its download host. Not in release builds.
    #[cfg(debug_assertions)]
    pub fn for_tests(base: &str, download: &str) -> Self {
        Self { api: base.into(), web: base.into(), download_origins: vec![download.into()] }
    }

    pub(crate) fn https_only(&self) -> bool {
        self.web.starts_with("https://")
    }

    /// Where the newest releases of `source` are listed; `None` without a valid source.
    pub fn releases_url(&self, source: &str) -> Option<String> {
        let source = parse_source(source).ok().filter(|s| !s.is_empty())?;
        Some(format!("{}/repos/{source}/releases?per_page=30", self.api))
    }

    /// `url` is exactly the download address of `asset` in release `tag` of `source`. GitHub answers with the
    /// repository's own spelling, so upper and lower case may differ there.
    pub fn is_asset_url(&self, url: &str, source: &str, tag: &str, asset: &str) -> bool {
        let Some(rest) = url.strip_prefix(self.web.as_str()).and_then(|rest| rest.strip_prefix('/')) else { return false };
        let (Some(repo), Some(path)) = (rest.get(..source.len()), rest.get(source.len()..)) else { return false };
        !source.is_empty()
            && parse_source(source).is_ok_and(|s| s == source)
            && is_plain_name(tag)
            && is_plain_name(asset)
            && repo.eq_ignore_ascii_case(source)
            && path == format!("/releases/download/{tag}/{asset}")
    }

    /// A download may be redirected to `url`: one of the listed servers, same scheme and port, no user name or password.
    pub fn is_download_redirect(&self, url: &reqwest::Url) -> bool {
        url.username().is_empty() && url.password().is_none() && self.download_origins.contains(&url.origin().ascii_serialization())
    }
}
