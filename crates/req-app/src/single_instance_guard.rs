//! One window per profile: opening a profile again brings its running window to the front and exits, instead of starting a
//! second process that would share the same files and the same MCP port. Runs on a custom data folder (off-screen
//! captures, tests) belong to no profile and are always allowed.

use crate::profiles::profile_windows::{APP_TITLE as TITLE, TITLE_SEPARATOR, bring_to_front_of};
use crate::profiles::profile_chooser;
use req_core::data_root::DataRoot;
use req_core::named_mutex::{Presence, exists};
use req_core::profile_store::ProfileStore;
use std::time::{Duration, Instant};

pub const APP_TITLE: &str = TITLE;

/// Set by the self-updater on the new exe it starts (value: the old process id, for logs).
pub const UPDATED_FROM_ENV: &str = "REQ_STUDIO_UPDATED_FROM";

/// How long a second start waits for the window of the first, which may be starting too.
const WINDOW_WAIT: Duration = Duration::from_secs(5);

/// What is in front, the profile, the app. `profile`: only where there is more than one.
pub fn window_title(open: Option<&str>, profile: Option<&str>) -> String {
    [open, profile, Some(APP_TITLE)].into_iter().flatten().collect::<Vec<_>>().join(TITLE_SEPARATOR)
}

/// Returns normally when this process may run; otherwise focuses the other instance and exits.
pub fn ensure_single_instance() {
    let store = ProfileStore::of_user();
    let Some(key) = DataRoot::current().profile() else { return };
    let name = store.dirs().instance_name(&key);
    // Started by the self-updater: the old instance is quitting, so wait for it to release the mutex instead of exiting.
    let wait_for_old = std::env::var_os(UPDATED_FROM_ENV).is_some();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match Presence::take(&name) {
            Ok(Some(held)) => {
                // Deliberately leaked: the mutex must live as long as the process.
                std::mem::forget(held);
                break;
            }
            // No lock can be made at all: better a second window than none.
            Err(error) => {
                req_core::error_log::note_error("couldn't lock the profile for one window", error.as_ref());
                break;
            }
            Ok(None) if !wait_for_old => {
                focus_running_instance(&name);
                std::process::exit(0);
            }
            Ok(None) if Instant::now() >= deadline => {
                // The old process outlived the wait. If it still shows a window it did not quit after
                // all: leave it as the one running app. If it has no window it is stuck shutting down;
                // exiting here would leave no app at all once it dies, so run anyway (the old one
                // cannot show anything any more).
                if bring_to_front_of(&name) {
                    std::process::exit(0);
                }
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    // Between the choice and the lock it may have been deleted.
    if let Err(error) = store.checked_root(&key) {
        profile_chooser::ask(format!("{error:#}"));
    }
}

fn focus_running_instance(name: &str) {
    let until = Instant::now() + WINDOW_WAIT;
    while !bring_to_front_of(name) && exists(name) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::window_title;

    #[test]
    fn the_title_names_the_profile_only_when_told() {
        assert_eq!(window_title(None, None), "DntRequest");
        assert_eq!(window_title(Some("Get user"), None), "Get user · DntRequest");
        assert_eq!(window_title(Some("Get user"), Some("Work")), "Get user · Work · DntRequest");
        assert_eq!(window_title(None, Some("Work")), "Work · DntRequest");
    }
}
