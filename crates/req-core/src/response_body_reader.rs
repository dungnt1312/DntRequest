//! Reads a response body: unpacks it while counting the received bytes, keeps a small body in
//! memory and streams a large one to a temporary file, which is removed with the response.

use crate::content_encoding::ContentEncoding;
use anyhow::{Result, anyhow};
use reqwest::header::{CONTENT_LENGTH, HeaderMap};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Larger bodies go to disk; this much of the start stays in memory.
pub const SPILL_BYTES: usize = 2 * 1024 * 1024;

/// A body on disk. It holds raw response data, so on Windows the open handle makes the system
/// delete the file when the last copy of the response is dropped or the process ends in any way,
/// and keeps other processes from deleting it before that.
#[derive(Debug)]
pub struct BodyFile {
    pub path: PathBuf,
    pub len: usize,
    handle: File,
}

#[cfg(not(windows))]
impl Drop for BodyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(windows)]
fn create_body_file(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ_WRITE: u32 = 0xC000_0000;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_READ_WRITE: u32 = 0x3;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .access_mode(GENERIC_READ_WRITE | DELETE)
        .share_mode(FILE_SHARE_READ_WRITE)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
}

#[cfg(not(windows))]
fn create_body_file(path: &Path) -> std::io::Result<File> {
    File::create(path)
}

pub(crate) struct ReadBody {
    pub head: Vec<u8>,
    pub file: Option<Arc<BodyFile>>,
    pub wire_bytes: Option<usize>,
}

fn body_dir() -> PathBuf {
    std::env::temp_dir().join("req-studio-bodies")
}

/// Deletes the files an earlier run left behind (power loss, an older version). Files of a running
/// process are held open and stay. Called at start-up.
pub fn remove_stale_body_files() {
    let Ok(entries) = std::fs::read_dir(body_dir()) else { return };
    for entry in entries.flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
}

struct Counting<R> {
    inner: R,
    count: usize,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.count += read;
        Ok(read)
    }
}

/// Refuses a body whose unpacked size is over `limit`. The error text never holds the URL.
pub(crate) fn read_response_body(headers: &HeaderMap, body: impl Read, limit: u64) -> Result<ReadBody> {
    let too_large = || anyhow!("response too large (over {} MB)", limit / (1024 * 1024));
    if headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).is_some_and(|len| len > limit) {
        return Err(too_large());
    }
    let mut source = BufReader::new(Counting { inner: body, count: 0 });
    // A HEAD or 204 answer may announce an encoding and send nothing.
    let nothing = source.fill_buf().map_err(without_url)?.is_empty();
    let encoding = ContentEncoding::of(headers).filter(|_| !nothing);
    let (head, file) = match encoding {
        Some(encoding) => store(&mut encoding.unpack(&mut source), limit, too_large)?,
        None => store(&mut source, limit, too_large)?,
    };
    Ok(ReadBody { head, file, wire_bytes: encoding.map(|_| source.get_ref().count) })
}

fn store(from: &mut impl Read, limit: u64, too_large: impl Fn() -> anyhow::Error) -> Result<(Vec<u8>, Option<Arc<BodyFile>>)> {
    let mut head = Vec::new();
    from.by_ref().take(SPILL_BYTES as u64 + 1).read_to_end(&mut head).map_err(without_url)?;
    if head.len() as u64 > limit {
        return Err(too_large());
    }
    if head.len() <= SPILL_BYTES {
        return Ok((head, None));
    }

    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(body_dir())?;
    let path = body_dir().join(format!("{}-{}.body", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    // Owned at once, so every early return below deletes the file.
    let mut body = BodyFile { handle: create_body_file(&path)?, path, len: head.len() };
    body.handle.write_all(&head)?;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let read = from.read(&mut chunk).map_err(without_url)?;
        if read == 0 {
            break;
        }
        body.len += read;
        if body.len as u64 > limit {
            return Err(too_large());
        }
        body.handle.write_all(&chunk[..read])?;
    }
    head.truncate(SPILL_BYTES);
    head.shrink_to_fit();
    Ok((head, Some(Arc::new(body))))
}

/// reqwest wraps its own error (whose text ends with the full URL) in the `io::Error` of a read.
fn without_url(error: std::io::Error) -> anyhow::Error {
    let kind = error.kind();
    match error.into_inner().map(|inner| inner.downcast::<reqwest::Error>()) {
        Some(Ok(inner)) => anyhow!(inner.without_url()),
        Some(Err(other)) => anyhow!("{other}"),
        None => anyhow!(std::io::Error::from(kind)),
    }
}
