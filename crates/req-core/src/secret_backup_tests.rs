//! What a backup does with sign-ins and commands, which only the crate itself can look into.

use crate::command_secret::{CommandError, CommandSecret};
use crate::command_secret_program::ensure_unchanged;
use crate::common::{Fixture, TOKEN};
use crate::oauth2_settings::OAuthSettings;
use crate::secret_backup::write_secret_backup;
use crate::secret_backup_restore::SecretBackup;
use crate::secret_vault::{read_vault, update_vault};
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;

const PASSWORD: &str = "correct horse battery";

/// The vault is empty: the same folder on a computer that has never seen it.
fn forgotten(f: &Fixture) -> Workspace {
    f.ws.clone().with_data_dir(f.dir.join("new-data"))
}

fn sign_in(token_url: &str) -> OAuthSettings {
    OAuthSettings { token_url: token_url.into(), client_id: "app".into(), client_secret: "client-secret-1".into(), refresh_token: "refresh-token-1".into(), ..Default::default() }
}

#[test]
fn a_sign_in_comes_back_and_never_replaces_one() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    f.trusted("shop").change_oauth("dev", |now| *now = sign_in("https://login.test/token")).unwrap();
    let file = f.dir.join("mine.dntsecrets");
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();

    let there = forgotten(&f);
    let backup = SecretBackup::open(&there, &file, PASSWORD).unwrap();
    let shown = backup.rows()[0].lines().join("\n");
    assert!(shown.contains("login.test") && !shown.contains("secret-1") && !shown.contains("token-1"), "{shown}");
    assert_eq!(backup.restore(&[0]).restored.text(), "1 secret, 1 OAuth 2 sign-in, 1 allowed host");
    let oauth = TrustedCollection::open(&there, "shop").unwrap().oauth_of("dev");
    assert!(oauth == sign_in("https://login.test/token") && oauth.can_refresh());

    TrustedCollection::open(&there, "shop").unwrap().change_oauth("dev", |now| *now = sign_in("https://own.test/token")).unwrap();
    let again = SecretBackup::open(&there, &file, PASSWORD).unwrap().restore(&[0]);
    assert_eq!((again.restored.text().as_str(), again.kept), ("nothing", 2));
    assert_eq!(TrustedCollection::open(&there, "shop").unwrap().oauth_of("dev").token_url, "https://own.test/token");
}

#[test]
fn a_command_comes_back_but_runs_only_after_the_user_saved_it() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let command = CommandSecret { program: "cmd".into(), arguments: vec!["/c".into(), "echo argument-password".into()], ..Default::default() };
    f.environments("shop").save_command("dev", "session", command).unwrap();
    let file = f.dir.join("mine.dntsecrets");
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();

    let there = forgotten(&f);
    let backup = SecretBackup::open(&there, &file, PASSWORD).unwrap();
    let shown = backup.rows()[0].lines().join("\n");
    assert!(shown.contains("session") && shown.contains("cmd") && !shown.contains("argument-password"), "{shown}");
    let result = backup.restore(&[0]);
    assert_eq!(result.restored.commands, 1);
    assert!(result.text().contains("save"), "{}", result.text());
    let stored = TrustedCollection::open(&there, "shop").unwrap().command("dev", "session").unwrap();
    assert_eq!((stored.program.as_str(), stored.arguments.len(), stored.resolved.as_str()), ("cmd", 2, ""));
    assert_eq!(ensure_unchanged(&stored, &there), Err(CommandError::NotSet));
}

/// Without a secret value it is still worth a backup, and is not called "0 secrets".
#[test]
fn a_collection_with_a_sign_in_or_a_command_only_is_counted() {
    let f = Fixture::new();
    f.trusted("shop").change_oauth("dev", |now| *now = sign_in("https://login.test/token")).unwrap();
    f.environments("shop").save_command("live", "key", CommandSecret { program: "cmd".into(), ..Default::default() }).unwrap_err();
    f.environments("shop").save(&crate::environment_store::Environment { name: "live".into(), ..Default::default() }).unwrap();
    f.environments("shop").save_command("live", "key", CommandSecret { program: "cmd".into(), ..Default::default() }).unwrap();
    let file = f.dir.join("mine.dntsecrets");
    assert_eq!(write_secret_backup(&f.ws, &file, PASSWORD).unwrap().scope.text(), "1 OAuth 2 sign-in, 1 secret command of 1 collection");
    let empty = Workspace::open(f.dir.join("empty")).unwrap().with_data_dir(f.dir.join("empty-data"));
    let shown = SecretBackup::open(&empty, &file, PASSWORD).unwrap().rows()[0].lines().join("\n");
    assert!(shown.starts_with("1 OAuth 2 sign-in, 1 secret command."), "{shown}");
}

/// Approvals, yeses and what is only there to be hidden.
#[test]
fn nothing_else_of_the_vault_comes_along() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let id = f.trusted("shop").id().to_string();
    update_vault(&f.data_dir, &id, |data| {
        data.confirmed_captures = vec!["yes".into()];
        data.agent_scripts = vec!["script".into()];
        data.hosts_without_certificate_check = vec!["127.0.0.1:80".into()];
        data.environment_mut("dev").command_values_to_hide = Default::default();
    })
    .unwrap();
    let file = f.dir.join("mine.dntsecrets");
    write_secret_backup(&f.ws, &file, PASSWORD).unwrap();
    let there = forgotten(&f);
    SecretBackup::open(&there, &file, PASSWORD).unwrap().restore(&[0]);
    let data = read_vault(there.data_dir(), &id).unwrap().unwrap();
    assert!(data.confirmed_captures.is_empty() && data.agent_scripts.is_empty() && data.hosts_without_certificate_check.is_empty());
    assert_eq!(data.environment("dev").secrets["token"], TOKEN);
}
