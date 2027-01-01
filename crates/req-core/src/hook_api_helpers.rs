//! `crypto`, `encoding` and `time` of a script. Every signature and hash is noted for the mask: it is made from a
//! secret more often than not.

use crate::app_paths::now_ms;
use crate::dynamic_values::{iso_timestamp, uuid};
use crate::hook_engine_globals::or_throw;
use crate::hook_run_state::HookRun;
use crate::secret_mask_forms::{base64_forms, hex_forms};
use crate::url_query_codec::{decode_component, encode_component};
use base64::Engine;
use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use base64::engine::DecodePaddingMode;
use hmac::{Hmac, Mac};
use md5::Md5;
use rquickjs::{Ctx, Function, Object, Result};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::sync::Arc;

type Refusable<T> = std::result::Result<T, String>;

/// Takes text with and without `=` at the end.
const ANY_PADDING: GeneralPurpose = GeneralPurpose::new(&alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent));

pub(crate) fn add_helpers<'js>(host: &Object<'js>, run: &Arc<HookRun>) -> Result<()> {
    let ctx = host.ctx();
    let noted = run.clone();
    host.set("hmac", Function::new(ctx.clone(), move |ctx: Ctx<'js>, hash: String, key: String, key_encoding: String, data: String, encoding: String| {
        or_throw(&ctx, key_bytes(key, &key_encoding).and_then(|key| hmac(&hash, &key, data.as_bytes())).and_then(|bytes| noted_text(&noted, &bytes, &encoding)))
    })?)?;
    let noted = run.clone();
    host.set("digest", Function::new(ctx.clone(), move |ctx: Ctx<'js>, hash: String, data: String, encoding: String| {
        or_throw(&ctx, digest(&hash, data.as_bytes()).and_then(|bytes| noted_text(&noted, &bytes, &encoding)))
    })?)?;
    host.set("randomUuid", Function::new(ctx.clone(), |ctx: Ctx<'js>| or_throw(&ctx, uuid().map_err(|e| e.to_string())))?)?;
    host.set("base64Encode", Function::new(ctx.clone(), |text: String| STANDARD.encode(text))?)?;
    host.set("base64Decode", Function::new(ctx.clone(), |ctx: Ctx<'js>, text: String| or_throw(&ctx, base64_decode(&text)))?)?;
    host.set("urlEncode", Function::new(ctx.clone(), |text: String| encode_component(&text))?)?;
    host.set("urlDecode", Function::new(ctx.clone(), |ctx: Ctx<'js>, text: String| or_throw(&ctx, decode_component(&text).ok_or_else(|| "the decoded bytes are not text".into())))?)?;
    host.set("hexEncode", Function::new(ctx.clone(), |text: String| { let [lower, _] = hex_forms(text.as_bytes()); lower })?)?;
    host.set("now", Function::new(ctx.clone(), || now_ms() as f64)?)?;
    host.set("iso", Function::new(ctx.clone(), || iso_timestamp(now_ms()))?)
}

/// A signature is made of bytes, so one that is the key of the next one comes in as it was given out.
fn key_bytes(key: String, encoding: &str) -> Refusable<Vec<u8>> {
    match encoding {
        "text" => Ok(key.into_bytes()),
        "hex" => {
            let digits = key.chars().map(|digit| digit.to_digit(16).map(|digit| digit as u8)).collect::<Option<Vec<u8>>>();
            digits.filter(|digits| digits.len() % 2 == 0).map(|digits| digits.chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect()).ok_or_else(|| "the key is not hex".into())
        }
        "base64" => ANY_PADDING.decode(key.replace('-', "+").replace('_', "/")).map_err(|_| "the key is not Base64".into()),
        _ => Err("keyEncoding is \"text\", \"hex\" or \"base64\"".into()),
    }
}

fn hmac(hash: &str, key: &[u8], data: &[u8]) -> Refusable<Vec<u8>> {
    fn sign<M: Mac + hmac::digest::KeyInit>(key: &[u8], data: &[u8]) -> Refusable<Vec<u8>> {
        let mut mac = <M as Mac>::new_from_slice(key).map_err(|e| e.to_string())?;
        mac.update(data);
        Ok(mac.finalize().into_bytes().to_vec())
    }
    match hash {
        "sha256" => sign::<Hmac<Sha256>>(key, data),
        "sha1" => sign::<Hmac<Sha1>>(key, data),
        _ => Err(format!("unknown hash {hash}")),
    }
}

fn digest(hash: &str, data: &[u8]) -> Refusable<Vec<u8>> {
    match hash {
        "sha256" => Ok(Sha256::digest(data).to_vec()),
        "md5" => Ok(Md5::digest(data).to_vec()),
        _ => Err(format!("unknown hash {hash}")),
    }
}

/// The result in the wanted encoding, after all its spellings joined the values to mask.
fn noted_text(run: &HookRun, bytes: &[u8], encoding: &str) -> Refusable<String> {
    let [hex, upper_hex] = hex_forms(bytes);
    let [base64, base64_unpadded, _, url_safe_unpadded] = base64_forms(bytes);
    let text = match encoding {
        "hex" => hex.clone(),
        "base64" => base64.clone(),
        _ => return Err("encoding is \"hex\" or \"base64\"".into()),
    };
    let spellings = [hex, upper_hex, base64, base64_unpadded, url_safe_unpadded];
    let mut trace = run.trace();
    if !trace.derived.contains(&spellings[0]) {
        if trace.derived.len() >= run.limits.derived * spellings.len() {
            return Err(format!("a hook can make at most {} different signatures and hashes", run.limits.derived));
        }
        trace.derived.extend(spellings);
    }
    Ok(text)
}

/// Both alphabets, with or without padding.
fn base64_decode(text: &str) -> Refusable<String> {
    let bytes = ANY_PADDING.decode(text.replace('-', "+").replace('_', "/")).map_err(|_| "this is not Base64")?;
    String::from_utf8(bytes).map_err(|_| "the decoded bytes are not text".into())
}
