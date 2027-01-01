//! The file of a secrets backup: a header in plain bytes, then everything else encrypted with a key made from the
//! password (Argon2id, XChaCha20-Poly1305). The header is authenticated too, so no byte of the file can be changed.
//!
//! | bytes | what |
//! | --- | --- |
//! | 0..8 | `DNTRSBAK` |
//! | 8..10 | version |
//! | 10..22 | Argon2id: memory in KiB, passes, lanes |
//! | 22..38 | salt |
//! | 38..62 | nonce |
//! | 62.. | the encrypted JSON with its tag |
//!
//! Numbers are little-endian.

use anyhow::{Context, Result, anyhow, bail, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::io::Read;
use std::path::Path;
use zeroize::Zeroizing;

const MAGIC: [u8; 8] = *b"DNTRSBAK";
const VERSION: u16 = 1;
const SALT_AT: usize = 22;
const NONCE_AT: usize = 38;
const HEADER_BYTES: usize = 62;

const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
/// What a file may ask for. It is obeyed before the password is known to be right, so a crafted one must stay cheap.
const MAX_MEMORY_KIB: u32 = 256 * 1024;
const MAX_PASSES: u32 = 8;
const MAX_LANES: u32 = 4;

pub(crate) const MAX_FILE_BYTES: u64 = 16 << 20;

/// The same for everything that can be wrong after the version, so that it tells nobody what to try next.
const WRONG: &str = "The password is wrong, or the file is damaged.";

fn key(password: &str, salt: &[u8], (memory, passes, lanes): (u32, u32, u32)) -> Option<Zeroizing<[u8; 32]>> {
    let params = Params::new(memory, passes, lanes, Some(32)).ok()?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(password.as_bytes(), salt, key.as_mut()).ok()?;
    Some(key)
}

pub(crate) fn seal(plain: &[u8], password: &str) -> Result<Vec<u8>> {
    let mut file = Vec::with_capacity(HEADER_BYTES + plain.len() + 16);
    file.extend(MAGIC);
    file.extend(VERSION.to_le_bytes());
    [MEMORY_KIB, PASSES, 1].into_iter().for_each(|number| file.extend(number.to_le_bytes()));
    let mut random = [0; HEADER_BYTES - SALT_AT];
    getrandom::getrandom(&mut random).map_err(|error| anyhow!("cannot get random bytes: {error}"))?;
    file.extend(random);
    let key = key(password, &file[SALT_AT..NONCE_AT], (MEMORY_KIB, PASSES, 1)).context("cannot make a key from the password")?;
    let cipher = XChaCha20Poly1305::new(key.as_ref().into());
    let sealed = cipher.encrypt(XNonce::from_slice(&file[NONCE_AT..HEADER_BYTES]), Payload { msg: plain, aad: &file }).map_err(|_| anyhow!("cannot encrypt the backup"))?;
    file.extend(sealed);
    ensure!(file.len() as u64 <= MAX_FILE_BYTES, "there is more to back up than the {} MB a backup can hold", MAX_FILE_BYTES >> 20);
    Ok(file)
}

fn number(header: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
}

pub(crate) fn unseal(file: &[u8], password: &str) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(file.starts_with(&MAGIC), "This is not a secrets backup of DntRequest.");
    if let Some(version) = file.get(8..10) {
        ensure!(u16::from_le_bytes([version[0], version[1]]) <= VERSION, "This backup was made by a newer version of DntRequest. Update the app to restore it.");
    }
    let Some((header, sealed)) = file.split_at_checked(HEADER_BYTES) else { bail!(WRONG) };
    let (memory, passes, lanes) = (number(header, 10), number(header, 14), number(header, 18));
    ensure!(memory <= MAX_MEMORY_KIB && passes <= MAX_PASSES && lanes <= MAX_LANES, WRONG);
    let key = key(password, &header[SALT_AT..NONCE_AT], (memory, passes, lanes)).context(WRONG)?;
    let cipher = XChaCha20Poly1305::new(key.as_ref().into());
    let plain = cipher.decrypt(XNonce::from_slice(&header[NONCE_AT..]), Payload { msg: sealed, aad: header });
    plain.map(Zeroizing::new).map_err(|_| anyhow!(WRONG))
}

/// Whether `path` is a backup by its first bytes, whatever its name is.
pub(crate) fn is_backup_file(path: &Path) -> bool {
    let mut start = [0; MAGIC.len()];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut start)).is_ok() && start == MAGIC
}

/// Never more than a backup can be, whatever the file says about its size.
pub(crate) fn read_limited(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("Couldn't open {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).with_context(|| format!("Couldn't read {}", path.display()))?;
    ensure!(bytes.len() as u64 <= MAX_FILE_BYTES, "This file is too large to be a secrets backup.");
    Ok(bytes)
}
