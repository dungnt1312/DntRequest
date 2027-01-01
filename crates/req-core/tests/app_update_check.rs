//! Self-update check: semver comparison (with / without `v`), which release and which of its files are offered.

use req_core::app_update_check::{GhAsset, GhRelease, MAX_EXE_BYTES, UpdateCheck, UpdateInfo, is_newer, is_prerelease, newest_release, parse_version};
use req_core::app_update_source::UpdateServers;

const SOURCE: &str = "someone/DntRequest";

fn release(tag: &str, assets: &[&str]) -> GhRelease {
    let asset = |name: &&str| GhAsset { name: name.to_string(), browser_download_url: format!("https://github.com/{SOURCE}/releases/download/{tag}/{name}"), size: 42 };
    GhRelease { tag_name: tag.into(), draft: false, prerelease: false, assets: assets.iter().map(asset).collect() }
}

fn pick_portable(release: &GhRelease) -> Option<UpdateInfo> {
    req_core::app_update_check::pick_portable(&UpdateServers::github(), SOURCE, release)
}

fn check_release(release: &GhRelease, current: &str) -> UpdateCheck {
    req_core::app_update_check::check_release(&UpdateServers::github(), SOURCE, release, current)
}

#[test]
fn semver_compare_with_and_without_v() {
    assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
    assert_eq!(parse_version("1.2.3"), Some((1, 2, 3)));
    assert_eq!(parse_version("V0.10.0-beta.1"), Some((0, 10, 0)));
    assert_eq!(parse_version("1.2"), None);
    assert_eq!(parse_version("1.2.3.4"), None);
    assert_eq!(parse_version("latest"), None);

    assert!(is_newer("v0.2.0", "0.1.0"));
    assert!(is_newer("0.10.0", "v0.9.9")); // numeric, not text order
    assert!(is_newer("v1.0.0", "0.99.99"));
    assert!(!is_newer("v0.2.0", "0.2.0"));
    assert!(!is_newer("v0.1.9", "0.2.0"));
    assert!(!is_newer("nightly", "0.1.0"));
}

#[test]
fn picks_portable_exe_and_its_sha() {
    let r = release(
        "v0.3.0",
        &[
            "DntRequest-v0.3.0-windows-x64.zip",
            "DntRequest-v0.3.0-windows-x64.zip.sha256",
            "DntRequest-v0.3.0-portable.exe.sha256",
            "DntRequest-v0.3.0-portable.exe",
        ],
    );
    let info = pick_portable(&r).unwrap();
    assert_eq!(info.version, "0.3.0");
    assert_eq!(info.exe_name, "DntRequest-v0.3.0-portable.exe");
    assert!(info.exe_url.ends_with("/DntRequest-v0.3.0-portable.exe"));
    assert!(info.sha256_url.ends_with("/DntRequest-v0.3.0-portable.exe.sha256"));
    assert_eq!(info.notes_url, "https://github.com/someone/DntRequest/releases/tag/v0.3.0");
    assert_eq!(info.source, SOURCE);

    // No portable exe, or no matching .sha256 → nothing to install.
    assert!(pick_portable(&release("v0.3.0", &["DntRequest-v0.3.0-windows-x64.zip", "DntRequest-v0.3.0-windows-x64.zip.sha256"])).is_none());
    assert!(pick_portable(&release("v0.3.0", &["DntRequest-v0.3.0-portable.exe", "other.exe.sha256"])).is_none());

    // Only newer releases are offered.
    let full = &["DntRequest-v0.3.0-portable.exe", "DntRequest-v0.3.0-portable.exe.sha256"];
    assert!(matches!(check_release(&release("v0.3.0", full), "0.2.0"), UpdateCheck::Available(_)));
    for running in ["0.3.0", "0.3.1", "1.0.0", "unknown"] {
        assert_eq!(check_release(&release("v0.3.0", full), running), UpdateCheck::UpToDate, "{running}");
    }
}

/// Everything about a release that makes it one the app does not install by itself.
#[test]
fn assets_at_other_addresses_doubled_or_of_impossible_size_are_not_installed() {
    fn readdress(asset: &mut GhAsset, from: &str, to: &str) {
        asset.browser_download_url = asset.browser_download_url.replace(from, to);
    }
    let spoiled: [(&str, fn(&mut GhRelease)); 9] = [
        ("plain http", |r| readdress(&mut r.assets[0], "https:", "http:")),
        ("exe of another repository", |r| readdress(&mut r.assets[0], "someone", "other")),
        ("checksum of another repository", |r| readdress(&mut r.assets[1], "someone", "other")),
        ("exe of another release", |r| readdress(&mut r.assets[0], "/v0.3.0/", "/v0.2.0/")),
        ("another file name", |r| r.assets[0].browser_download_url.push_str("?x")),
        ("no size", |r| r.assets[0].size = 0),
        ("too large", |r| r.assets[0].size = MAX_EXE_BYTES + 1),
        ("two exes", |r| r.assets.push(GhAsset { name: "b-portable.exe".into(), ..r.assets[0].clone() })),
        ("a tag that does not fit into an address", |r| r.tag_name = "v0.3.0+a/b".into()),
    ];
    assert!(pick_portable(&release("v0.3.0", FULL)).is_some());
    for (what, spoil) in spoiled {
        let mut release = release("v0.3.0", FULL);
        spoil(&mut release);
        assert!(pick_portable(&release).is_none(), "{what}");
        let UpdateCheck::NotInstallable { version, notes_url } = check_release(&release, "0.2.0") else { panic!("{what}") };
        assert_eq!(version, "0.3.0");
        assert!(notes_url.starts_with("https://github.com/someone/DntRequest/releases"), "{notes_url}");
    }
}

const FULL: &[&str] = &["DntRequest-v0.3.0-portable.exe", "DntRequest-v0.3.0-portable.exe.sha256"];

#[test]
fn pre_release_versions_are_never_offered() {
    assert!(is_prerelease("v0.3.0-rc.1"));
    assert!(is_prerelease("0.3.0-beta"));
    assert!(!is_prerelease("v0.3.0"));
    assert!(!is_prerelease("v0.3.0+build-5")); // build metadata only
    assert_eq!(check_release(&release("v0.3.0-rc.1", FULL), "0.2.0"), UpdateCheck::UpToDate);
    assert!(matches!(check_release(&release("v0.3.0", FULL), "0.2.0"), UpdateCheck::Available(_)));
}

/// Shaped like the answer of `GET /repos/{owner}/{repo}/releases`: newest date first, fields the app does not use included.
const RELEASE_LIST: &str = r#"[
  {"id": 5, "tag_name": "v0.5.0", "name": "draft", "draft": true, "prerelease": true, "html_url": "https://github.com/o/r/releases/tag/v0.5.0", "assets": []},
  {"id": 4, "tag_name": "v0.3.1", "name": "DntRequest v0.3.1", "draft": false, "prerelease": true, "body": "fix of an old line",
   "html_url": "https://github.com/o/r/releases/tag/v0.3.1", "author": {"login": "o"}, "assets": []},
  {"id": 3, "tag_name": "v0.10.0", "name": "DntRequest v0.10.0", "draft": false, "prerelease": true, "body": null,
   "html_url": "https://github.com/o/r/releases/tag/v0.10.0",
   "assets": [
     {"id": 31, "name": "DntRequest-v0.10.0-portable.exe", "size": 41000000, "state": "uploaded",
      "browser_download_url": "https://github.com/o/r/releases/download/v0.10.0/DntRequest-v0.10.0-portable.exe"},
     {"id": 32, "name": "DntRequest-v0.10.0-portable.exe.sha256", "size": 99,
      "browser_download_url": "https://github.com/o/r/releases/download/v0.10.0/DntRequest-v0.10.0-portable.exe.sha256"},
     {"id": 33, "name": "DntRequest-v0.10.0-windows-x64.zip", "size": 40000000,
      "browser_download_url": "https://github.com/o/r/releases/download/v0.10.0/DntRequest-v0.10.0-windows-x64.zip"}]},
  {"id": 2, "tag_name": "v0.11.0-rc.1", "draft": false, "prerelease": true, "html_url": "", "assets": []},
  {"id": 1, "tag_name": "nightly", "draft": false, "prerelease": false, "html_url": "", "assets": []}
]"#;

#[test]
fn highest_published_version_of_the_release_list_is_offered() {
    let releases: Vec<GhRelease> = serde_json::from_str(RELEASE_LIST).unwrap();
    // Not the draft, not the newest by date, not the -rc tag; 0.10 is above 0.3.
    assert_eq!(newest_release(&releases, "0.3.0").unwrap().tag_name, "v0.10.0");
    let info = req_core::app_update_check::pick_portable(&UpdateServers::github(), "o/r", newest_release(&releases, "0.3.0").unwrap()).unwrap();
    assert_eq!((info.version.as_str(), info.exe_name.as_str(), info.exe_size), ("0.10.0", "DntRequest-v0.10.0-portable.exe", 41_000_000));
    assert_eq!(info.sha256_url, "https://github.com/o/r/releases/download/v0.10.0/DntRequest-v0.10.0-portable.exe.sha256");
}

#[test]
fn marked_pre_releases_are_offered_only_before_version_one() {
    let marked = |tag: &str| GhRelease { prerelease: true, ..release(tag, FULL) };
    let releases = [marked("v2.0.0"), release("v1.1.0", FULL)];
    assert_eq!(newest_release(&releases, "0.9.0").unwrap().tag_name, "v2.0.0");
    assert_eq!(newest_release(&releases, "1.0.0").unwrap().tag_name, "v1.1.0");
    assert!(newest_release(&[marked("v1.1.0")], "1.0.0").is_none());
}

#[test]
fn newer_release_without_installable_assets_is_reported() {
    // Newer, but the .sha256 is missing → "newer, cannot auto-install" with the release link.
    let r = release("v0.3.0", &["DntRequest-v0.3.0-portable.exe"]);
    assert_eq!(check_release(&r, "0.2.0"), UpdateCheck::NotInstallable { version: "0.3.0".into(), notes_url: "https://github.com/someone/DntRequest/releases/tag/v0.3.0".into() });
    // Not newer → plain up to date, whatever the assets.
    assert_eq!(check_release(&r, "0.3.0"), UpdateCheck::UpToDate);
}

/// Live GitHub API (network), of the repository in REQ_STUDIO_TEST_RELEASES: `cargo test -p req-core --test app_update_check -- --ignored`.
#[test]
#[ignore]
fn live_newest_release_has_portable_asset() {
    use req_core::app_update_check::{Fetched, fetch_releases};
    use req_core::app_update_state::UpdateState;
    let source = std::env::var("REQ_STUDIO_TEST_RELEASES").expect("owner/repo to ask");
    let github = UpdateServers::github();
    let mut state = UpdateState { source: source.clone(), ..UpdateState::default() };
    let ask = |state: &UpdateState| fetch_releases(&github, &state.check_request(false, 1, "0.0.1").unwrap()).unwrap();
    let Fetched::Modified { releases, etag } = ask(&state) else { panic!("no ETag sent, 304 impossible") };
    let release = newest_release(&releases, "0.0.1").expect("a published release");
    let info = req_core::app_update_check::pick_portable(&github, &source, release).expect("newest release has *-portable.exe + .sha256");
    println!("newest {} → {} ({} bytes)", release.tag_name, info.exe_name, info.exe_size);
    // Sending the ETag back must give a 304 (no quota cost).
    if etag.is_some() {
        state.remember_etag("0.0.1", etag);
        assert!(matches!(ask(&state), Fetched::NotModified));
    }
}
