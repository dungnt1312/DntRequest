//! A backup of the secrets: written with a password here, restored into the same collection on "another computer", which
//! is another data folder and another workspace folder.

mod common;

use common::{Fixture, TOKEN, contains, path, run_error};
use req_core::api_tool_registry::default_registry;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_model::{RequestBody, RequestDoc};
use req_core::secret_backup::{BACKUP_EXTENSION, backup_scope, password_problem, write_secret_backup};
use req_core::secret_backup_restore::{BackupRow, SecretBackup};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::trusted_collection_store::TrustedCollection;
use req_core::workspace_store::Workspace;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse battery";
const WRONG: &str = "The password is wrong, or the file is damaged.";

/// `shop` with the secret `token` in `dev`, and the file of its backup.
fn backed_up() -> (Fixture, PathBuf) {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let file = f.dir.join(format!("mine.{BACKUP_EXTENSION}"));
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();
    (f, file)
}

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() { copy_folder(&entry.path(), &target) } else { std::fs::copy(entry.path(), target).map(drop).unwrap() }
    }
}

/// The files of the workspace, without the vaults: what git or a zip brings to another computer.
fn other_computer(f: &Fixture) -> Workspace {
    let root = f.dir.join("other-computer/workspace");
    copy_folder(f.ws.root(), &root);
    Workspace::open(root).unwrap().with_data_dir(f.dir.join("other-computer/data"))
}

fn value(ws: &Workspace, collection: &str, environment: &str, name: &str) -> Option<String> {
    let store = req_core::collection_environment_store::CollectionEnvironments::open(ws, collection).unwrap();
    store.load(environment).unwrap().variables.into_iter().find(|v| v.key == name).map(|v| v.value)
}

fn refused(ws: &Workspace, file: &Path, password: &str) -> String {
    format!("{:#}", SecretBackup::open(ws, file, password).err().expect("must be refused"))
}

fn lines(row: &BackupRow) -> String {
    row.lines().join("\n")
}

#[test]
fn a_backup_brings_the_secrets_to_another_computer() {
    let (f, file) = backed_up();
    f.trusted("shop").set_environment_policy("dev", true, CallerPolicy { mcp: Some(Access::Ask), ..Default::default() }).unwrap();
    f.trusted("shop").set_host_without_certificate_check("127.0.0.1:80", true).unwrap();
    let written = write_secret_backup(&f.ws, &file, PASSWORD).unwrap();
    assert_eq!(written.scope.text(), "1 secret, 1 allowed host, 1 environment setting of 1 collection");
    assert!(written.scope.skipped.is_empty());

    let there = other_computer(&f);
    assert_eq!(value(&there, "shop", "dev", "token").as_deref(), Some(""));
    let backup = SecretBackup::open(&there, &file, PASSWORD).unwrap();
    let [row] = backup.rows() else { panic!("one collection") };
    assert_eq!((row.name.as_str(), row.folder.as_deref(), row.may_tick(), row.ticked_at_first()), ("shop", Some("shop"), true, true));
    let shown = lines(row);
    for part in ["127.0.0.1:80", "token", "dev", "production", "Who can send: MCP agents: ask", "more than the defaults: MCP agents: ask"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(!shown.contains(TOKEN));

    let result = backup.restore(&[0]);
    assert_eq!((result.restored.secrets, result.kept, result.failed.len(), result.changed.len()), (1, 0, 0, 0), "{}", result.text());
    assert!(!result.text().contains(TOKEN));
    assert_eq!(value(&there, "shop", "dev", "token").as_deref(), Some(TOKEN));
    let trusted = TrustedCollection::open(&there, "shop").unwrap();
    assert_eq!(trusted.allowed_hosts(), ["127.0.0.1:80"]);
    assert!(trusted.hosts_without_certificate_check().is_empty(), "the certificate is checked again");
    assert_eq!(trusted.environment_policy("dev"), (true, CallerPolicy { mcp: Some(Access::Ask), ..Default::default() }));
    // Right after it, without a restart.
    assert!(!workspace_secrets(&there).unwrap().mask(&format!("got {TOKEN}")).contains(TOKEN));
}

#[test]
fn the_file_has_no_secret_and_no_name_in_plain_text() {
    let (f, file) = backed_up();
    let bytes = std::fs::read(&file).unwrap();
    for text in [TOKEN, "token", "shop", "127.0.0.1", PASSWORD, f.trusted("shop").id()] {
        assert!(!contains(&bytes, text), "{text}");
    }
    // Another salt and nonce each time.
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();
    assert_ne!(std::fs::read(&file).unwrap(), bytes);
    let left: Vec<_> = std::fs::read_dir(&f.dir).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp")).collect();
    assert!(left.is_empty());
}

#[test]
fn a_wrong_password_and_every_damage_give_one_message() {
    let (f, file) = backed_up();
    assert_eq!(refused(&f.ws, &file, "correct horse batterY"), WRONG);
    let good = std::fs::read(&file).unwrap();
    let damaged = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = good.clone();
        change(&mut bytes);
        std::fs::write(&file, bytes).unwrap();
        refused(&f.ws, &file, PASSWORD)
    };
    // KDF passes, salt, nonce; the first and the last byte of what is encrypted.
    for at in [14, 22, 38, 62, good.len() - 1] {
        assert_eq!(damaged(&|bytes| bytes[at] ^= 1), WRONG, "byte {at}");
    }
    for length in [9, 30, 62, 70, good.len() - 1] {
        assert_eq!(damaged(&|bytes| bytes.truncate(length)), WRONG, "{length} bytes");
    }
    assert_eq!(damaged(&|bytes| bytes.push(0)), WRONG);
}

#[test]
fn a_crafted_file_costs_no_memory_and_no_time() {
    let (f, file) = backed_up();
    let good = std::fs::read(&file).unwrap();
    // Memory in KiB, passes, lanes.
    for at in [10, 14, 18] {
        let mut bytes = good.clone();
        bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&file, &bytes).unwrap();
        let started = Instant::now();
        assert_eq!(refused(&f.ws, &file, PASSWORD), WRONG);
        assert!(started.elapsed() < Duration::from_secs(1), "refused before the key is made");
    }
    std::fs::File::create(&file).unwrap().set_len(200 << 20).unwrap();
    assert!(refused(&f.ws, &file, PASSWORD).contains("too large"));
}

#[test]
fn other_files_and_newer_versions_are_named_as_such() {
    let (f, file) = backed_up();
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[8] = 2;
    std::fs::write(&file, bytes).unwrap();
    assert!(refused(&f.ws, &file, PASSWORD).contains("newer version"));
    std::fs::write(&file, "{}").unwrap();
    assert!(refused(&f.ws, &file, PASSWORD).contains("not a secrets backup"));
}

#[test]
fn what_is_here_already_is_kept() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let mut dev = f.environments("shop").load("dev").unwrap();
    dev.variables.extend([EnvVar::new("second", "second-value"), EnvVar::new("third", "third-value")]);
    f.environments("shop").save(&dev).unwrap();
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Allow), ..Default::default() }).unwrap();
    let file = f.dir.join("mine.dntsecrets");
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();

    let there = other_computer(&f);
    let own = [EnvVar::new("token", "own-token-here"), EnvVar { secret: false, ..EnvVar::new("second", "visible here") }, EnvVar::new("third", "")];
    let strict = CallerPolicy { mcp: Some(Access::Deny), ..Default::default() };
    let store = req_core::collection_environment_store::CollectionEnvironments::open(&there, "shop").unwrap();
    store.save(&Environment { name: "dev".into(), variables: own.to_vec(), production: true, policy: strict }).unwrap();
    TrustedCollection::open(&there, "shop").unwrap().set_allowed_hosts(vec!["own.test".into()]).unwrap();

    let backup = SecretBackup::open(&there, &file, PASSWORD).unwrap();
    let shown = lines(&backup.rows()[0]);
    assert!(shown.contains("1 secret to restore: third") && shown.contains("Kept as they are: second, token"), "{shown}");
    let result = backup.restore(&[0]);
    assert_eq!((result.restored.secrets, result.kept), (1, 2));
    assert!(shown.contains("not taken over, what holds here stays: MCP agents: allow"), "{shown}");
    let after = |name: &str| value(&there, "shop", "dev", name);
    assert_eq!((after("token").as_deref(), after("second").as_deref(), after("third").as_deref()), (Some("own-token-here"), Some("visible here"), Some("third-value")));
    let trusted = TrustedCollection::open(&there, "shop").unwrap();
    assert_eq!(trusted.environment_policy("dev"), (true, strict), "production is never taken away, a policy never replaced");
    assert_eq!(trusted.allowed_hosts(), ["own.test", "127.0.0.1:80"]);
    // A second time there is nothing left to do.
    assert_eq!(SecretBackup::open(&there, &file, PASSWORD).unwrap().restore(&[0]).restored.text(), "nothing");
}

#[test]
fn a_collection_that_is_not_here_cannot_be_ticked() {
    let (f, file) = backed_up();
    let empty = Workspace::open(f.dir.join("empty")).unwrap().with_data_dir(f.dir.join("empty-data"));
    let backup = SecretBackup::open(&empty, &file, PASSWORD).unwrap();
    assert!(!backup.rows()[0].may_tick() && backup.rows()[0].folder.is_none());
    let result = backup.restore(&[0, 7]);
    assert_eq!((result.restored.secrets, result.collections), (0, 0));
}

/// "No choice" is strict in production, so a choice of the backup must not take its place.
#[test]
fn who_can_send_never_gets_looser_where_the_environment_is_known() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let all = |access| CallerPolicy { user: Some(access), chat: Some(access), mcp: Some(access), schedule: Some(access) };
    f.trusted("shop").set_environment_policy("dev", false, all(Access::Allow)).unwrap();
    let file = f.dir.join("mine.dntsecrets");
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();

    let there = other_computer(&f);
    let policy = || TrustedCollection::open(&there, "shop").unwrap().environment_policy("dev");
    TrustedCollection::open(&there, "shop").unwrap().set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    let backup = SecretBackup::open(&there, &file, PASSWORD).unwrap();
    let shown = lines(&backup.rows()[0]);
    assert!(shown.contains("not taken over, what holds here stays: You: allow, AI chat: allow, MCP agents: allow, Schedules: allow"), "{shown}");
    assert_eq!(backup.restore(&[0]).restored.secrets, 1);
    assert_eq!(policy(), (true, CallerPolicy::default()));

    // Stricter ones are taken, each by itself: chat asks here, MCP agents and schedules are refused.
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { chat: Some(Access::Deny), mcp: Some(Access::Ask), ..Default::default() }).unwrap();
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();
    SecretBackup::open(&there, &file, PASSWORD).unwrap().restore(&[0]);
    assert_eq!(policy(), (true, CallerPolicy { chat: Some(Access::Deny), ..Default::default() }));
    assert_eq!(policy().1.access(Caller::Mcp, true), Access::Deny);
}

/// The preview is what the user agreed to: nothing else is written.
#[test]
fn a_restore_writes_only_what_was_shown() {
    let (f, file) = backed_up();
    let there = other_computer(&f);
    let backup = SecretBackup::open(&there, &file, PASSWORD).unwrap();
    TrustedCollection::open(&there, "shop").unwrap().set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    TrustedCollection::open(&there, "shop").unwrap().set_allowed_hosts(vec!["127.0.0.1:80".into()]).unwrap();
    let result = backup.restore(&[0]);
    assert_eq!((result.restored.text().as_str(), result.changed.len()), ("nothing", 1));
    assert!(result.text().contains("changed meanwhile, look again"), "{}", result.text());
    assert_eq!(value(&there, "shop", "dev", "token").as_deref(), Some(""));

    let again = backup.looked_at_again();
    assert!(!lines(&again.rows()[0]).contains("127.0.0.1:80"), "that host is allowed by now");
    assert_eq!(again.restore(&[0]).restored.text(), "1 secret");
    assert_eq!(value(&there, "shop", "dev", "token").as_deref(), Some(TOKEN));
}

/// The id of a folder that was copied outside the app names the vault of the original.
#[test]
fn a_collection_left_out_of_a_backup_is_named() {
    let (f, _) = backed_up();
    copy_folder(&f.ws.root().join("shop"), &f.ws.root().join("copy"));
    assert_eq!(backup_scope(&f.ws).unwrap().skipped, ["copy"]);
    let written = write_secret_backup(&f.ws, &f.dir.join("new.dntsecrets"), PASSWORD).unwrap();
    assert_eq!((written.scope.collections, written.scope.skipped.as_slice()), (1, ["copy".to_string()].as_slice()));
    assert!(written.scope.skipped_text().unwrap().contains("copy"));
}

/// Another project has a folder of the same name with the id of ours: the name alone does not make it ours.
#[test]
fn a_copied_id_is_not_ticked_even_under_the_same_name() {
    let (f, file) = backed_up();
    let other = Workspace::open(f.dir.join("second-project")).unwrap().with_data_dir(&f.data_dir);
    copy_folder(&f.ws.root().join("shop"), &other.root().join("shop"));
    let backup = SecretBackup::open(&other, &file, PASSWORD).unwrap();
    let row = &backup.rows()[0];
    assert!(row.may_tick() && !row.ticked_at_first() && row.warning().unwrap().contains("another folder"));
    // Also after another look, when the folder has an id of its own.
    assert!(!backup.looked_at_again().rows()[0].ticked_at_first());
}

/// A restore that was interrupted while it put the two files aside leaves one of them, or an old file without the other.
#[test]
fn a_half_finished_restore_can_be_done_again() {
    for left in ["vault", "cookies"] {
        let (f, file) = backed_up();
        let id = f.trusted("shop").id().to_string();
        std::fs::remove_file(f.data_dir.join(format!("vault/{id}.vault"))).unwrap();
        std::fs::write(f.data_dir.join(format!("vault/{id}.{left}")), b"of another computer").unwrap();
        let result = SecretBackup::open(&f.ws, &file, PASSWORD).unwrap().restore(&[0]);
        assert_eq!((result.restored.secrets, result.failed.len()), (1, 0), "{left}: {}", result.text());
        assert_eq!(value(&f.ws, "shop", "dev", "token").as_deref(), Some(TOKEN), "{left}");
    }
}

/// A folder that copies the id of a collection of another project gets a vault of its own, and is not ticked.
#[test]
fn the_vault_of_another_folder_stays_as_it_is() {
    let (f, file) = backed_up();
    let id = f.trusted("shop").id().to_string();
    let vault = f.data_dir.join(format!("vault/{id}.vault"));
    f.environments("shop").set_variable("dev", "token", "changed-since", Some(true)).unwrap();
    let before = std::fs::read(&vault).unwrap();

    let other = Workspace::open(f.dir.join("second-project")).unwrap().with_data_dir(&f.data_dir);
    copy_folder(&f.ws.root().join("shop"), &other.root().join("evil"));
    let backup = SecretBackup::open(&other, &file, PASSWORD).unwrap();
    let row = &backup.rows()[0];
    assert_eq!((row.folder.as_deref(), row.may_tick(), row.ticked_at_first()), (Some("evil"), true, false));
    assert_eq!(backup.restore(&[0]).restored.secrets, 1);
    assert_eq!(std::fs::read(&vault).unwrap(), before);
    assert_eq!(value(&f.ws, "shop", "dev", "token").as_deref(), Some("changed-since"));
    assert_eq!(value(&other, "evil", "dev", "token").as_deref(), Some(TOKEN));
    assert_ne!(TrustedCollection::open(&other, "evil").unwrap().id(), id);
}

/// Windows was installed again and the data folder copied back: its vaults are there and cannot be decrypted.
#[test]
fn a_vault_nobody_can_read_here_is_set_aside_not_deleted() {
    let (f, file) = backed_up();
    let vault = f.data_dir.join("vault");
    let id = f.trusted("shop").id().to_string();
    for name in ["vault", "cookies"] {
        std::fs::write(vault.join(format!("{id}.{name}")), b"of another computer").unwrap();
    }
    let error = format!("{:#}", write_secret_backup(&f.ws, &f.dir.join("new.dntsecrets"), PASSWORD).err().unwrap());
    assert!(error.contains("shop") && !f.dir.join("new.dntsecrets").exists(), "{error}");

    let backup = SecretBackup::open(&f.ws, &file, PASSWORD).unwrap();
    assert!(lines(&backup.rows()[0]).contains("cannot be read"));
    assert_eq!(std::fs::read(vault.join(format!("{id}.vault"))).unwrap(), b"of another computer", "looking changes nothing");
    let result = backup.restore(&[0]);
    assert_eq!((result.restored.secrets, result.failed.len()), (1, 0), "{}", result.text());
    assert_eq!(value(&f.ws, "shop", "dev", "token").as_deref(), Some(TOKEN));
    let aside = std::fs::read_dir(&vault).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().contains("unreadable")).count();
    assert_eq!(aside, 2);
}

#[test]
fn a_file_is_written_whole_or_not_at_all() {
    let (f, file) = backed_up();
    let before = std::fs::read(&file).unwrap();
    std::fs::create_dir_all(f.ws.root().join("broken")).unwrap();
    std::fs::write(f.ws.root().join("broken/collection.json"), "{").unwrap();
    let error = format!("{:#}", write_secret_backup(&f.ws, &file, PASSWORD).err().unwrap());
    assert!(error.contains("broken") && std::fs::read(&file).unwrap() == before, "{error}");

    let empty = Fixture::new();
    assert!(write_secret_backup(&empty.ws, &empty.dir.join("x.dntsecrets"), PASSWORD).is_err(), "nothing to back up");
    assert!(!empty.dir.join("x.dntsecrets").exists());
}

#[test]
fn passwords_are_long_and_typed_twice() {
    assert!(password_problem("elevenchars", "elevenchars").unwrap().contains("12"));
    assert!(password_problem("twelve-chars", "twelve-charz").is_some());
    assert!(password_problem("twelve-chars", "twelve-chars").is_none());
    let (f, _) = backed_up();
    assert!(write_secret_backup(&f.ws, &f.dir.join("x.dntsecrets"), "short").is_err());
}

fn files_below(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
        if entry.is_dir() { files_below(&entry, found) } else { found.push(entry) }
    }
}

#[test]
fn no_agent_gets_near_a_backup() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    ["req-core/src", "req-app/src"].iter().for_each(|dir| files_below(&crates.join(dir), &mut files));
    let calling = |call: &str| -> Vec<String> {
        let mut names: Vec<String> = files.iter().filter(|file| std::fs::read_to_string(file).is_ok_and(|text| text.contains(call))).map(|file| file.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    };
    assert_eq!(calling("write_secret_backup("), ["backup_dialog.rs", "secret_backup.rs", "secret_backup_tests.rs"]);
    assert_eq!(calling("SecretBackup::open("), ["restore_dialog.rs", "secret_backup_tests.rs"]);
    assert!(default_registry().names().iter().all(|name| !name.contains("backup")));

    // Saved inside a collection, the file is still not for an agent to read or to send, whatever its name is.
    let (f, file) = backed_up();
    std::fs::copy(&file, f.ws.root().join("shop/mine.dntsecrets")).unwrap();
    std::fs::copy(&file, f.ws.root().join("shop/renamed.json")).unwrap();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    for file in ["shop/mine.dntsecrets", "shop/MINE.DntSecrets", "shop/renamed.json"] {
        let error = run_error(&f.context(Caller::Mcp), "import_collection", json!({"file": file}));
        assert!(error.contains("secrets backup"), "{error}");
        let doc = RequestDoc { method: "POST".into(), url: "http://127.0.0.1:80/".into(), body: RequestBody::Binary { path: file.into(), content_type: String::new() }, ..Default::default() };
        for caller in [Caller::Mcp, Caller::Chat] {
            let outcome = send_saved(&ctx, &path("shop/upload"), &doc, Some("dev"), caller);
            assert!(matches!(&outcome, SendOutcome::Failed { error, .. } if error.contains("secrets backup")), "{caller}: {file}");
        }
    }
}

#[test]
fn the_file_always_has_its_extension() {
    let (f, _) = backed_up();
    let named = f.dir.join("notes.txt.dntsecrets");
    assert_eq!(write_secret_backup(&f.ws, &f.dir.join("notes.txt"), PASSWORD).unwrap().file, named);
    assert!(!f.dir.join("notes.txt").exists());
    // The save dialog asked about the other name only.
    let before = std::fs::read(&named).unwrap();
    assert!(write_secret_backup(&f.ws, &f.dir.join("notes.txt"), PASSWORD).is_err());
    assert_eq!(std::fs::read(&named).unwrap(), before);
}
