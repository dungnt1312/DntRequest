//! Which profile this process is for, decided first thing in `main`, and starting the process of another one.

use super::{profile_chooser, profile_windows};
use anyhow::{Context, Result};
use req_core::data_root::{DATA_DIR_VARIABLE, DataRoot};
use req_core::named_mutex::Presence;
use req_core::profile_registry::ProfileKey;
use req_core::profile_store::ProfileStore;
use req_core::start_arguments::{StartArguments, StartChoice, choose_data_root};

/// Fixes the data root of the process. `Some`: the arguments of `run`. When there is no profile to open it does not
/// return: the user chooses one, or a `run` ends with exit code 2.
pub fn decide() -> Option<Vec<String>> {
    let is_run = std::env::args_os().skip(1).any(|arg| arg == "run");
    let store = ProfileStore::of_user();
    let args = match StartArguments::parse(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) if is_run => refuse(&format!("{error:#}")),
        Err(error) => profile_chooser::ask(format!("{error:#}.")),
    };
    let root = match choose_data_root(&args, std::env::var_os(DATA_DIR_VARIABLE), &store) {
        Ok(StartChoice::Root(root)) => root,
        Ok(StartChoice::Ask { reason }) if args.run.is_some() => refuse(&reason),
        Ok(StartChoice::Ask { reason }) => profile_chooser::ask(reason),
        // Going on with other data than asked for would write where nobody wanted it.
        Err(error) => refuse(&format!("{error:#}")),
    };
    if args.run.is_some() {
        hold_for_the_run(&store, &root);
    }
    if let Err(error) = root.fix() {
        refuse(&format!("{error:#}"));
    }
    args.run
}

fn refuse(why: &str) -> ! {
    crate::command_line::use_parent_console();
    eprintln!("{why}");
    std::process::exit(2)
}

/// While the run goes on its profile cannot be deleted. Default never can.
fn hold_for_the_run(store: &ProfileStore, root: &DataRoot) {
    let Some(key @ ProfileKey::Other(_)) = root.profile() else { return };
    match Presence::join(&store.dirs().run_name(&key)) {
        // For as long as the process lives.
        Ok(presence) => std::mem::forget(presence),
        Err(error) => refuse(&format!("{error:#}")),
    }
    // It may have been deleted a moment before.
    if let Err(error) = store.checked_root(&key) {
        refuse(&format!("{error:#}"));
    }
}

/// Brings the window of the profile to the front, or starts it.
pub fn open_profile(store: &ProfileStore, key: &ProfileKey) -> Result<()> {
    if store.dirs().is_open(key) {
        // Without a window it is just starting, or just ending.
        profile_windows::bring_to_front_of(&store.dirs().instance_name(key));
        return Ok(());
    }
    let exe = std::env::current_exe().context("Couldn't find the program file.")?;
    let mut command = std::process::Command::new(exe);
    // The id, never the name. What this process was started with is not for the other one.
    command.args(["--profile", key.as_str()]).env_remove(DATA_DIR_VARIABLE).env_remove(crate::single_instance_guard::UPDATED_FROM_ENV);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A debug build is a console program: no window for that.
        command.creation_flags(0x0800_0000);
    }
    command.spawn().map(drop).context("Couldn't start another DntRequest window.")
}
