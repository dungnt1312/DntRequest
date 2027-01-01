//! Several panels on one workspace share one drafts file: none loses what another one typed.

use req_core::draft_store::{Draft, DraftStore};
use req_core::editor_panel_id::EditorPanelId;
use req_core::request_model::{AuthConfig, RequestDoc};
use std::path::PathBuf;

const ONE: EditorPanelId = EditorPanelId(1);
const TWO: EditorPanelId = EditorPanelId(2);

struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("req-panel-drafts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn store(&self) -> DraftStore {
        DraftStore::new(&self.0, &self.0.join("ws"))
    }

    fn files(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.0.join("drafts")).unwrap().map(|entry| entry.unwrap().path()).collect()
    }

    fn stored(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&self.files()[0]).unwrap()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn draft(panel: Option<EditorPanelId>, url: &str) -> Draft {
    let auth = AuthConfig::Bearer { token: format!("typed-for-{url}") };
    Draft { panel, path: Some("shop/orders".into()), doc: RequestDoc { url: url.into(), auth, ..Default::default() }, base: Some(RequestDoc::default()), index: 0, active: true }
}

fn urls(drafts: &[Draft]) -> Vec<&str> {
    drafts.iter().map(|draft| draft.doc.url.as_str()).collect()
}

#[test]
fn two_panels_keep_each_others_drafts() {
    let folder = Folder::new("two");
    let store = folder.store();
    store.save_panel(ONE, &[draft(None, "one")]).unwrap();
    store.save_panel(TWO, &[draft(None, "two"), draft(None, "three")]).unwrap();
    store.save_panel(ONE, &[draft(None, "one again")]).unwrap();
    assert_eq!(store.claim(TWO, &[ONE, TWO]).unwrap().drafts, [draft(Some(TWO), "two"), draft(Some(TWO), "three")]);
    assert_eq!(store.claim(ONE, &[ONE, TWO]).unwrap().drafts, [draft(Some(ONE), "one again")]);
    // Closing its last unsaved tab takes away only its own.
    store.save_panel(TWO, &[]).unwrap();
    assert_eq!(urls(&store.claim(ONE, &[ONE, TWO]).unwrap().drafts), ["one again"]);
    store.save_panel(ONE, &[]).unwrap();
    assert!(folder.files().is_empty(), "no drafts, no file");
}

/// Files of versions without panels, sealed and in the clear.
#[test]
fn old_drafts_go_to_the_first_panel() {
    let folder = Folder::new("old");
    let store = folder.store();
    store.save_panel(ONE, &[draft(None, "sealed")]).unwrap();
    let mut old = folder.stored();
    old[0].as_object_mut().unwrap().remove("panel");
    let mut in_clear = serde_json::to_value(draft(None, "clear")).unwrap();
    in_clear.as_object_mut().unwrap().remove("panel");
    old.as_array_mut().unwrap().push(in_clear);
    std::fs::write(&folder.files()[0], old.to_string()).unwrap();

    let first = store.claim(ONE, &[ONE, TWO]).unwrap();
    assert_eq!((first.drafts, first.lost_credentials), (vec![draft(Some(ONE), "sealed"), draft(Some(ONE), "clear")], 0));
    assert!(store.claim(TWO, &[ONE, TWO]).unwrap().drafts.is_empty(), "the file says at once whose they are");
    assert!(!folder.stored().to_string().contains("typed-for"));
}

#[test]
fn a_released_draft_is_claimed_again() {
    let folder = Folder::new("released");
    let store = folder.store();
    store.save_panel(ONE, &[draft(None, "one")]).unwrap();
    store.save_panel(TWO, &[draft(None, "two")]).unwrap();
    store.release(ONE).unwrap();
    assert_eq!(urls(&store.claim(TWO, &[TWO]).unwrap().drafts), ["one", "two"]);
    // A panel that left without a word (a crash) holds nothing back either.
    assert_eq!(urls(&store.claim(ONE, &[ONE]).unwrap().drafts), ["one", "two"]);
}

#[test]
fn other_entries_stay_encrypted_byte_for_byte() {
    let folder = Folder::new("sealed");
    let store = folder.store();
    store.save_panel(ONE, &[draft(None, "one")]).unwrap();
    // Not even this Windows user can open it: it still has to survive.
    let mut stored = folder.stored();
    stored[0]["sealed_auth"] = "AAAA".into();
    stored[0]["of_a_later_version"] = 7.into();
    std::fs::write(&folder.files()[0], stored.to_string()).unwrap();
    store.save_panel(TWO, &[draft(None, "two")]).unwrap();
    store.claim(TWO, &[ONE, TWO]).unwrap();
    store.release(TWO).unwrap();
    let after = folder.stored();
    assert_eq!(after[0], stored[0]);
    assert!(after[1]["sealed_auth"].is_string() && !after.to_string().contains("typed-for"));
}

#[test]
fn an_unreadable_file_is_set_aside_once() {
    for (tag, damaged) in [("json", "{broken"), ("number", "[5]"), ("entry", r#"[{"panel": 1, "doc": 5}]"#)] {
        let folder = Folder::new(tag);
        let store = folder.store();
        store.save_panel(ONE, &[draft(None, "one")]).unwrap();
        let file = folder.files().remove(0);
        std::fs::write(&file, damaged).unwrap();
        assert!(store.claim(ONE, &[ONE]).unwrap_err().to_string().contains("damaged"), "{tag}");
        assert_eq!(std::fs::read_to_string(file.with_extension("bad")).unwrap(), damaged);
        assert!(store.claim(ONE, &[ONE]).unwrap().drafts.is_empty());
        store.save_panel(ONE, &[draft(None, "two")]).unwrap();
        assert_eq!(urls(&store.claim(ONE, &[ONE]).unwrap().drafts), ["two"]);
    }
}
/// The panel the tab goes to writes first: ending in between leaves the draft twice, never not at all.
#[test]
fn a_moved_draft_is_in_the_file_once() {
    let folder = Folder::new("moved");
    let store = folder.store();
    store.save_panel(ONE, &[draft(None, "stays"), draft(None, "moves")]).unwrap();
    store.save_panel(TWO, &[draft(None, "was here"), draft(None, "moves")]).unwrap();
    assert_eq!(urls(&store.claim(ONE, &[ONE, TWO]).unwrap().drafts), ["stays", "moves"], "still there");
    store.save_panel(ONE, &[draft(None, "stays")]).unwrap();
    assert_eq!(urls(&store.claim(ONE, &[ONE, TWO]).unwrap().drafts), ["stays"]);
    assert_eq!(store.claim(TWO, &[ONE, TWO]).unwrap().drafts, [draft(Some(TWO), "was here"), draft(Some(TWO), "moves")]);
}