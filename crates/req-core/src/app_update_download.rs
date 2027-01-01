//! Self-update: the checksum file and the download of the exe into a file that is already open.
//! No total timeout for the exe: a stalled connection (no bytes for `stall_timeout`) or a dropped one is retried,
//! resuming with `Range: bytes=<done>-`; the download can be cancelled. Nothing beyond the announced size is written.

use crate::app_update_check::UpdateInfo;
use crate::app_update_http::read_limited;
use anyhow::{Context, Result, anyhow};
use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

pub const MAX_CHECKSUM_BYTES: u64 = 1024;

/// The download was cancelled by the user (`<exe>.new` is already removed).
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("update download cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// Knobs of the resumable download (the defaults are what the app uses).
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    /// No bytes for this long = the attempt is dropped and resumed.
    pub stall_timeout: Duration,
    /// Consecutive attempts without any new byte before giving up.
    pub max_retries: u32,
    /// Upper bound of one HTTP request; only there so an abandoned reader thread ends eventually
    /// (a resumed attempt continues where the previous one stopped).
    pub request_timeout: Duration,
    /// Pause before retry n (n × this, at most 5 ×).
    pub retry_pause: Duration,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self { stall_timeout: Duration::from_secs(30), max_retries: 4, request_timeout: Duration::from_secs(20 * 60), retry_pause: Duration::from_secs(2) }
    }
}

/// The hash in a `.sha256` file, lower case. The file is what `scripts/package-release.ps1` writes and nothing else:
/// one line, `<64 hex digits>  <file name>` with two spaces, ended by LF or by the end of the file. `None` for
/// anything else, or when it names another file than `asset`.
pub fn parse_checksum(text: &[u8], asset: &str) -> Option<String> {
    let line = text.strip_suffix(b"\n").unwrap_or(text);
    let (hash, rest) = line.split_at_checked(64)?;
    let name = rest.strip_prefix(b"  ")?;
    // A second line would be part of `name`.
    (hash.iter().all(u8::is_ascii_hexdigit) && !asset.is_empty() && name == asset.as_bytes()).then(|| String::from_utf8_lossy(hash).to_ascii_lowercase())
}

/// The SHA-256 the release names for its exe.
pub fn fetch_checksum(client: &Client, info: &UpdateInfo) -> Result<String> {
    let response = client.get(&info.sha256_url).timeout(Duration::from_secs(30)).send().and_then(Response::error_for_status);
    let response = response.map_err(reqwest::Error::without_url).context("couldn't download the .sha256 file")?;
    let text = read_limited(response, MAX_CHECKSUM_BYTES).context("couldn't read the .sha256 file")?;
    parse_checksum(&text, &info.exe_name).with_context(|| format!("the .sha256 file is not one line with the checksum of {}", info.exe_name))
}

/// How one attempt ended; `Err` only for cancel and local file errors.
enum Attempt {
    Complete,
    /// Connection dropped / stalled / 5xx: resume.
    Retry(anyhow::Error),
    /// 404, another size, a forbidden redirect: more tries will not help.
    Fatal(anyhow::Error),
}

/// One download into `file`. `on_progress(done, total)` is called on the way.
pub struct Download<'a> {
    pub client: &'a Client,
    pub options: &'a DownloadOptions,
    pub info: &'a UpdateInfo,
    pub cancel: &'a AtomicBool,
    pub on_progress: &'a mut dyn FnMut(u64, u64),
}

impl Download<'_> {
    /// Attempts until exactly the announced bytes are in `file` and on the disk.
    pub fn run(&mut self, file: &mut File) -> Result<()> {
        let mut done = 0u64;
        let mut failures = 0u32;
        loop {
            self.check_cancelled()?;
            let before = done;
            match self.attempt(file, &mut done)? {
                // Before the swap: a power cut right after the restart must not leave a zero-filled exe.
                Attempt::Complete => return file.sync_all().context("couldn't write the update"),
                Attempt::Fatal(error) => return Err(error),
                Attempt::Retry(error) => {
                    failures = if done > before { 1 } else { failures + 1 };
                    if failures > self.options.max_retries {
                        return Err(error.context("the update download failed after several attempts"));
                    }
                    let pause_until = Instant::now() + self.options.retry_pause * failures.min(5);
                    while Instant::now() < pause_until {
                        self.check_cancelled()?;
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
    }

    fn check_cancelled(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(Cancelled.into()) } else { Ok(()) }
    }

    /// One request (with `Range` when resuming).
    fn attempt(&mut self, file: &mut File, done: &mut u64) -> Result<Attempt> {
        let size = self.info.exe_size;
        let mut request = self.client.get(&self.info.exe_url).timeout(self.options.request_timeout);
        if *done > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={done}-"));
        }
        let response = match request.send().map_err(reqwest::Error::without_url) {
            Ok(response) => response,
            Err(err) if err.is_redirect() => return Ok(Attempt::Fatal(anyhow::Error::new(err).context("couldn't download the update"))),
            Err(err) => return Ok(Attempt::Retry(anyhow::Error::new(err).context("couldn't connect to the download server"))),
        };
        let status = response.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            // The partial file is not usable as a prefix: start over.
            *done = 0;
            return Ok(Attempt::Retry(anyhow!("the server refused to resume (HTTP 416)")));
        }
        if status.is_server_error() {
            return Ok(Attempt::Retry(anyhow!("the server returned HTTP {status}")));
        }
        if !status.is_success() {
            return Ok(Attempt::Fatal(anyhow!("couldn't download the update (HTTP {status})")));
        }
        // 206 = the server honours the range; a plain 200 sends the whole body again: restart.
        if status != StatusCode::PARTIAL_CONTENT {
            *done = 0;
        }
        if response.content_length().is_some_and(|length| length != size - *done) {
            return Ok(Attempt::Fatal(size_error()));
        }
        file.set_len(*done).and_then(|()| file.seek(std::io::SeekFrom::Start(*done))).context("couldn't write the update")?;
        let chunks = read_on_a_thread(response, size - *done);
        self.write_chunks(&chunks, file, done)
    }

    fn write_chunks(&mut self, chunks: &Receiver<std::io::Result<Vec<u8>>>, file: &mut File, done: &mut u64) -> Result<Attempt> {
        let size = self.info.exe_size;
        let mut last_data = Instant::now();
        loop {
            self.check_cancelled()?;
            match chunks.recv_timeout(Duration::from_millis(200)) {
                // A clean end before the announced size (e.g. a chunked body cut by a proxy) is a drop too.
                Ok(Ok(chunk)) if chunk.is_empty() && *done < size => return Ok(Attempt::Retry(anyhow!("the server closed early ({done} / {size} bytes)"))),
                Ok(Ok(chunk)) if chunk.is_empty() => return Ok(Attempt::Complete),
                Ok(Ok(chunk)) if *done + chunk.len() as u64 > size => return Ok(Attempt::Fatal(size_error())),
                Ok(Ok(chunk)) => {
                    file.write_all(&chunk).context("couldn't write the update")?;
                    *done += chunk.len() as u64;
                    last_data = Instant::now();
                    (self.on_progress)(*done, size);
                }
                Ok(Err(err)) => return Ok(Attempt::Retry(anyhow::Error::new(err).context("connection lost while downloading"))),
                Err(RecvTimeoutError::Timeout) if last_data.elapsed() < self.options.stall_timeout => {}
                Err(RecvTimeoutError::Timeout) => return Ok(Attempt::Retry(anyhow!("no data received for {} seconds", self.options.stall_timeout.as_secs()))),
                Err(RecvTimeoutError::Disconnected) => return Ok(Attempt::Retry(anyhow!("connection lost while downloading"))),
            }
        }
    }
}

fn size_error() -> anyhow::Error {
    anyhow!("the size of the download is not the one GitHub announced")
}

/// Reads run on their own thread so a dead connection can be detected (and the app cancelled) without a total timeout;
/// an abandoned reader ends at `request_timeout` at the latest. An empty chunk is the end. At most one byte more than
/// `expected` is read, enough to see that there is more.
fn read_on_a_thread(response: Response, expected: u64) -> Receiver<std::io::Result<Vec<u8>>> {
    let (tx, rx) = sync_channel(8);
    std::thread::spawn(move || {
        let mut body = response.take(expected + 1);
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let chunk = body.read(&mut buf).map(|n| buf[..n].to_vec());
            let last = !matches!(&chunk, Ok(chunk) if !chunk.is_empty());
            if tx.send(chunk).is_err() || last {
                break;
            }
        }
    });
    rx
}
