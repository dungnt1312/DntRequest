//! The arguments the app is started with, and which data root they lead to. Nothing is created here: an unknown profile
//! is a question to the user.

use crate::data_root::{DATA_DIR_VARIABLE, DataRoot, RootKind, checked_data_dir};
use crate::profile_registry::ProfileKey;
use crate::profile_store::ProfileStore;
use crate::shown_text::one_line;
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct StartArguments {
    /// Name or id.
    pub profile: Option<String>,
    pub data_dir: Option<OsString>,
    /// What follows `run`, without the two above.
    pub run: Option<Vec<String>>,
}

pub enum StartChoice {
    Root(DataRoot),
    /// No profile to open: the user has to choose one, and reads why.
    Ask { reason: String },
}

impl StartArguments {
    /// `args` without the program.
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let (mut found, mut rest) = (Self::default(), Vec::new());
        while let Some(arg) = args.next() {
            if arg == "--profile" {
                let name = args.next().context("--profile needs the name or id of a profile")?;
                ensure!(found.profile.replace(name.to_string_lossy().into_owned()).is_none(), "--profile can be given once only");
            } else if arg == "--data-dir" {
                ensure!(found.data_dir.replace(args.next().context("--data-dir needs a folder")?).is_none(), "--data-dir can be given once only");
            } else {
                rest.push(arg.to_string_lossy().into_owned());
            }
        }
        if rest.first().is_some_and(|arg| arg == "run") {
            found.run = Some(rest.split_off(1));
        }
        Ok(found)
    }
}

/// Arguments, then `REQ_STUDIO_DATA_DIR` (`variable`), then the profile used last; `run` without either is Default.
pub fn choose_data_root(args: &StartArguments, variable: Option<OsString>, store: &ProfileStore) -> Result<StartChoice> {
    ensure!(args.profile.is_none() || args.data_dir.is_none(), "use --profile or --data-dir, not both");
    let custom = args.data_dir.clone().map(|dir| (dir, "--data-dir"));
    let custom = custom.or_else(|| variable.filter(|_| args.profile.is_none()).map(|dir| (dir, DATA_DIR_VARIABLE)));
    if let Some((dir, said_by)) = custom {
        return Ok(StartChoice::Root(DataRoot { dir: checked_data_dir(dir, said_by)?, kind: RootKind::Custom }));
    }
    let key = match &args.profile {
        Some(asked) => match store.find(asked) {
            Some(key) => key,
            None => return Ok(StartChoice::Ask { reason: format!("There is no profile \"{}\".", one_line(asked, 60)) }),
        },
        None if args.run.is_some() => ProfileKey::Default,
        None => store.load().registry.last_used(),
    };
    Ok(match store.checked_root(&key) {
        Ok(root) => StartChoice::Root(root),
        Err(error) => StartChoice::Ask { reason: format!("This profile cannot be opened: {error:#}") },
    })
}
