//! Drafts on disk: credentials typed into the auth fields are never readable there.

use req_core::draft_store::{Draft, DraftStore};
use req_core::editor_panel_id::EditorPanelId;
use req_core::request_model::{AuthConfig, RequestDoc};
use std::path::PathBuf;

const PANEL: EditorPanelId = EditorPanelId(1);

struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("req-drafts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        std::fs::read_dir(self.0.join("drafts")).unwrap().next().unwrap().unwrap().path()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn drafts() -> Vec<Draft> {
    let doc = |auth| RequestDoc { url: "http://a.test".into(), auth, ..Default::default() };
    [
        AuthConfig::Bearer { token: "typed-token-1".into() },
        AuthConfig::Basic { username: "typed-user".into(), password: "typed-password-2".into() },
        AuthConfig::ApiKey { key: "X-Key".into(), value: "typed-key-3".into(), in_query: false },
        AuthConfig::None,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, auth)| Draft { panel: Some(PANEL), path: None, base: Some(doc(auth.clone())), doc: doc(auth), index, active: index == 1 })
    .collect()
}

#[test]
fn typed_credentials_are_sealed_and_come_back() {
    let folder = Folder::new("sealed");
    let store = DraftStore::new(&folder.0, &folder.0);
    store.save_panel(PANEL, &drafts()).unwrap();
    let text = std::fs::read_to_string(folder.file()).unwrap();
    assert!(!text.contains("typed-") && text.contains("http://a.test"), "{text}");
    let loaded = store.claim(PANEL, &[PANEL]).unwrap();
    assert_eq!((loaded.drafts, loaded.lost_credentials), (drafts(), 0));
}

#[test]
fn a_draft_whose_credentials_cannot_be_opened_comes_back_without_them() {
    let folder = Folder::new("lost");
    let store = DraftStore::new(&folder.0, &folder.0);
    store.save_panel(PANEL, &drafts()).unwrap();
    let mut stored: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.file()).unwrap()).unwrap();
    // As on another machine or account.
    stored[0]["sealed_auth"] = "AAAA".into();
    std::fs::write(folder.file(), stored.to_string()).unwrap();
    let loaded = store.claim(PANEL, &[PANEL]).unwrap();
    assert_eq!(loaded.lost_credentials, 1);
    assert_eq!(loaded.drafts[0].doc.auth, AuthConfig::Bearer { token: String::new() });
    assert_eq!(loaded.drafts[1..], drafts()[1..]);
}

/// A file of an older version holds them in the clear until it is read once.
#[test]
fn an_old_file_is_sealed_when_it_is_read() {
    let folder = Folder::new("old");
    let store = DraftStore::new(&folder.0, &folder.0);
    store.save_panel(PANEL, &drafts()).unwrap();
    std::fs::write(folder.file(), serde_json::to_string(&drafts()).unwrap()).unwrap();
    assert_eq!(store.claim(PANEL, &[PANEL]).unwrap().drafts, drafts());
    assert!(!std::fs::read_to_string(folder.file()).unwrap().contains("typed-"));
}
