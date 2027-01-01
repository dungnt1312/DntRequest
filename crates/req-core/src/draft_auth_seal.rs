//! The auth fields of a draft on disk: what is typed into them is often a real password or token,
//! so they are encrypted for the current Windows user (DPAPI) and blank in the readable part.

use crate::windows_dpapi_secret::{protect, unprotect};
use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

const SEALED: &str = "sealed_auth";
/// Where a stored draft holds an auth config.
const PLACES: [&str; 2] = ["doc", "base"];

/// Empties every text of an auth config but its type. Returns whether there was any.
fn blank(auth: &mut Value) -> bool {
    let mut had = false;
    for (_, value) in auth.as_object_mut().into_iter().flatten().filter(|(key, _)| *key != "type") {
        if let Value::String(text) = value {
            had |= !text.is_empty();
            text.clear();
        }
    }
    had
}

/// Whether a stored draft still shows its auth fields (written by an older version).
pub(crate) fn is_open(draft: &Value) -> bool {
    PLACES.iter().any(|place| draft.get(place).and_then(|doc| doc.get("auth")).is_some_and(|auth| blank(&mut auth.clone())))
}

pub(crate) fn seal(draft: &mut Value) -> Result<()> {
    if !is_open(draft) {
        return Ok(());
    }
    let auths = json!(PLACES.map(|place| draft[place]["auth"].clone()));
    let blob = protect(&serde_json::to_vec(&auths)?).context("cannot encrypt the auth fields of a draft")?;
    for place in PLACES {
        if let Some(auth) = draft.get_mut(place).and_then(|doc| doc.get_mut("auth")) {
            blank(auth);
        }
    }
    draft[SEALED] = json!(STANDARD.encode(blob));
    Ok(())
}

/// Puts the auth fields back. `false` = they cannot be opened here and stay blank.
pub(crate) fn unseal(draft: &mut Value) -> bool {
    let Some(sealed) = draft.as_object_mut().and_then(|d| d.remove(SEALED)) else { return true };
    let opened = sealed.as_str().and_then(|text| STANDARD.decode(text).ok()).and_then(|blob| unprotect(&blob).ok());
    let Some(auths) = opened.and_then(|plain| serde_json::from_slice::<Vec<Value>>(&plain).ok()) else {
        // Without its auth the base would look like a file that changed.
        draft["base"] = Value::Null;
        return false;
    };
    for (place, auth) in PLACES.iter().zip(auths) {
        if let Some(slot) = draft.get_mut(place).and_then(|doc| doc.get_mut("auth")) {
            *slot = auth;
        }
    }
    true
}
