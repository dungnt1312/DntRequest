//! Which repositories, download addresses, redirects and browser pages the updater accepts.

use req_core::app_update_source::{UpdateServers, parse_source, release_page_url};
use req_core::app_update_state::DEFAULT_UPDATE_SOURCE;

#[test]
fn only_names_github_allows_are_a_source() {
    for text in ["a-b/c.d", " https://github.com/a-b/c.d/ ", "github.com/a-b/c.d.git", "https://github.com/a-b/c.d"] {
        assert_eq!(parse_source(text).unwrap(), "a-b/c.d", "{text}");
    }
    assert_eq!(parse_source(DEFAULT_UPDATE_SOURCE).unwrap(), DEFAULT_UPDATE_SOURCE);
    assert_eq!(parse_source("a/.github").unwrap(), "a/.github");
    assert_eq!(parse_source("  ").unwrap(), "");
    let (owner, repo) = ("o".repeat(39), "r".repeat(100));
    assert!(parse_source(&format!("{owner}/{repo}")).is_ok());
    let wrong = [
        "owner", "/b", "a/", "a/b/c", "a/..", "a/.", "../b", "a/b?x", "a/b#x", "a/b%2e", "a b/c", "a/b c", "-a/b", "a-/b", "a--b/c", "a_b/c", "a.b/c", "\u{e9}/b", "a/\u{e9}",
        "a\\b/c", "user:pw@a/b", "http://github.com/a/b", "https://evil.test/a/b", "https://github.com.evil.test/a/b", "https://user@github.com/a/b", "a/.git", "a/b\nc",
    ];
    for text in wrong.map(String::from).into_iter().chain([format!("{owner}o/r"), format!("o/{repo}r")]) {
        assert!(parse_source(&text).is_err(), "{text}");
        assert!(UpdateServers::github().releases_url(&text).is_none() && release_page_url(&text, "v1.0.0").is_none(), "{text}");
    }
    assert_eq!(UpdateServers::github().releases_url("a/b").unwrap(), "https://api.github.com/repos/a/b/releases?per_page=30");
    assert_eq!(UpdateServers::github().releases_url(""), None);
}

#[test]
fn assets_must_belong_to_the_repository_and_the_release() {
    let ok = |url: &str| UpdateServers::github().is_asset_url(url, "Some-one/App", "v1.2.3", "a-portable.exe");
    assert!(ok("https://github.com/Some-one/App/releases/download/v1.2.3/a-portable.exe"));
    assert!(ok("https://github.com/some-ONE/app/releases/download/v1.2.3/a-portable.exe")); // GitHub's spelling
    let wrong = [
        "http://github.com/Some-one/App/releases/download/v1.2.3/a-portable.exe",
        "https://github.com/other/App/releases/download/v1.2.3/a-portable.exe",
        "https://github.com/Some-one/App2/releases/download/v1.2.3/a-portable.exe",
        "https://github.com/Some-one/App/releases/download/v1.2.2/a-portable.exe",
        "https://github.com/Some-one/App/releases/download/v1.2.3/b-portable.exe",
        "https://github.com/Some-one/App/releases/download/v1.2.3/a-portable.exe?x=1",
        "https://github.com/Some-one/App/releases/download/v1.2.3/a-portable.exe#x",
        "https://github.com/Some-one/App/releases/download/v1.2.3/../v1.2.3/a-portable.exe",
        "https://github.com/Some-one/App/raw/main/a-portable.exe",
        "https://github.com:444/Some-one/App/releases/download/v1.2.3/a-portable.exe",
        "https://user@github.com/Some-one/App/releases/download/v1.2.3/a-portable.exe",
        "https://github.com.evil.test/Some-one/App/releases/download/v1.2.3/a-portable.exe",
        "https://evil.test/github.com/Some-one/App/releases/download/v1.2.3/a-portable.exe",
        "https://github.com/\u{e9}",
        "not a url",
        "",
    ];
    for url in wrong {
        assert!(!ok(url), "{url}");
    }
    // Names that would need escaping are not used at all.
    let odd = "https://github.com/a/b/releases/download/v1/x y.exe";
    assert!(!UpdateServers::github().is_asset_url(odd, "a/b", "v1", "x y.exe"));
}

#[test]
fn downloads_are_redirected_to_githubs_download_servers_only() {
    let ok = |url: &str| UpdateServers::github().is_download_redirect(&reqwest::Url::parse(url).unwrap());
    assert!(ok("https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r"));
    assert!(ok("https://objects.githubusercontent.com/x"));
    for url in [
        "http://release-assets.githubusercontent.com/x",
        "https://release-assets.githubusercontent.com:8443/x",
        "https://user@release-assets.githubusercontent.com/x",
        "https://user:pw@release-assets.githubusercontent.com/x",
        "https://raw.githubusercontent.com/x",
        "https://release-assets.githubusercontent.com.evil.test/x",
        "https://github.com/other/repo/releases/download/v1/a.exe",
        "https://evil.test/x",
        "file:///c:/x",
    ] {
        assert!(!ok(url), "{url}");
    }
}

#[test]
fn the_browser_only_gets_release_pages_of_the_source() {
    assert_eq!(release_page_url("a/b", "v1.2.3").unwrap(), "https://github.com/a/b/releases/tag/v1.2.3");
    for tag in ["../../../evil/x", "v1?x", "v1#x", "v1/x", "", "..", "v1 2", "v1%2f"] {
        assert_eq!(release_page_url("a/b", tag).unwrap(), "https://github.com/a/b/releases", "{tag}");
    }
    assert_eq!(release_page_url("", "v1.2.3"), None);
}
