//! Chats saved before typed secrets were hidden are cleaned once at start-up, with every vault of this computer.

mod common;

use common::{Fixture, contains};
use req_core::chat_history_cleaning::{CLEANING_VERSION, clean_saved_chats};
use req_core::chat_history_library::rename_conversation;
use req_core::chat_history_store::{Conversation, StoredEntry, load_conversation};
use req_core::project_ref::ProjectKey;
use req_core::environment_store::{EnvVar, Environment};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

static ENV: Mutex<()> = Mutex::new(());

const SECRET: &str = "tok-9f8e7d6c5b4a-long";

struct Setup {
    f: Fixture,
    chats: PathBuf,
    _env: MutexGuard<'static, ()>,
}

fn setup() -> Setup {
    let env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    // SAFETY: every test of this binary holds `ENV` while the variable is used.
    unsafe { std::env::set_var("REQ_STUDIO_DATA_DIR", &f.data_dir) };
    let chats = f.data_dir.join("chats");
    std::fs::create_dir_all(&chats).unwrap();
    f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("token", SECRET)], ..Default::default() }).unwrap();
    Setup { f, chats, _env: env }
}

impl Setup {
    fn save(&self, id: &str, text: &str) -> PathBuf {
        let chat = Conversation {
            id: id.into(),
            title: text.chars().take(60).collect(),
            custom_title: Some(format!("about {text}")),
            project: Some(ProjectKey::of(&self.f.ws)),
            updated_ms: 7,
            messages: vec![json!({"role": "user", "content": text}), json!({"role": "assistant", "content": text})],
            entries: vec![StoredEntry::User { text: text.into(), images: 0 }, StoredEntry::Assistant(text.into())],
        };
        let file = self.chats.join(format!("{id}.json"));
        // Spaced differently than the app writes it: a file that needs no cleaning keeps its bytes.
        std::fs::write(&file, serde_json::to_vec_pretty(&chat).unwrap()).unwrap();
        file
    }
}

#[test]
fn a_saved_chat_loses_the_secret_and_others_keep_their_bytes() {
    let s = setup();
    let (dirty, clean) = (s.save("1", &format!("my token is {SECRET}")), s.save("2", "list my requests"));
    let broken = s.chats.join("3.json");
    std::fs::write(&broken, format!("{{ not a chat {SECRET}")).unwrap();
    let before = std::fs::read(&clean).unwrap();

    // No workspace is needed: the chat may belong to a folder that is not open.
    let report = clean_saved_chats(None).unwrap();
    assert_eq!((report.rewritten, report.unreadable), (1, 1));
    assert!(!contains(&std::fs::read(&dirty).unwrap(), SECRET));
    let chat = load_conversation("1").unwrap();
    assert_eq!((chat.messages[0]["content"].as_str(), chat.updated_ms), (Some("my token is {{token}}"), 7));
    assert_eq!(chat.custom_title.as_deref(), Some("about my token is {{token}}"));
    assert_eq!(std::fs::read(&clean).unwrap(), before);
    // It still knows its project, also after another title.
    rename_conversation("1", "mine").unwrap();
    assert_eq!(load_conversation("1").unwrap().project, Some(ProjectKey::of(&s.f.ws)));
    assert!(contains(&std::fs::read(&broken).unwrap(), SECRET), "what cannot be parsed is left alone");
}

#[test]
fn it_happens_once() {
    let s = setup();
    clean_saved_chats(None).unwrap();
    let marker = std::fs::read_to_string(s.f.data_dir.join("chats-cleaned-at-version")).unwrap();
    assert_eq!(marker, CLEANING_VERSION.to_string());
    let later = s.save("1", SECRET);
    assert_eq!(clean_saved_chats(None).unwrap().rewritten, 0);
    assert!(contains(&std::fs::read(&later).unwrap(), SECRET));
}

/// A vault that cannot be read may hold what stands in a chat: the others count, and the next start tries again.
#[test]
fn a_damaged_vault_does_not_stop_it_but_leaves_it_open() {
    let s = setup();
    std::fs::write(s.f.data_dir.join("vault").join(format!("{}.vault", "0".repeat(32))), b"garbage").unwrap();
    let dirty = s.save("1", SECRET);
    assert!(clean_saved_chats(None).is_err());
    assert!(!contains(&std::fs::read(&dirty).unwrap(), SECRET));
    assert!(!s.f.data_dir.join("chats-cleaned-at-version").exists());
}

/// At the first start after v0.1 the environments may not have been moved into a vault yet.
#[test]
fn secrets_in_old_environment_files_count() {
    let s = setup();
    const OLD: &str = "old-secret-value-1234";
    std::fs::create_dir_all(s.f.ws.root().join("environments")).unwrap();
    let old = json!({"name": "old", "variables": [{"key": "pass", "value": OLD, "secret": true}]});
    std::fs::write(s.f.ws.root().join("environments/old.env.json"), old.to_string()).unwrap();
    let dirty = s.save("1", OLD);
    assert_eq!(clean_saved_chats(Some(&s.f.ws)).unwrap().rewritten, 1);
    assert!(!contains(&std::fs::read(&dirty).unwrap(), OLD));
}
