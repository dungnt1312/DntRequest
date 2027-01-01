//! Bytes of one exchange, both ways: the body is streamed from its files, the answer is read piece
//! by piece, and every wait ends at once when the send is cancelled or its time is up. Dropping the
//! unfinished future closes the connection.

use crate::request_payload::{BodyFileRef, RequestPayload, Segment};
use anyhow::{Result, anyhow};
use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use std::collections::VecDeque;
use std::fs::File;
use std::future::Future;
use std::io::{self, Read};
use std::path::PathBuf;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

/// How often a waiting transfer looks at the cancel flag.
const POLL: Duration = Duration::from_millis(50);
const CHUNK: usize = 64 * 1024;

pub const CANCELLED: &str = "Cancelled";

/// Whether a send ended because the user stopped it.
pub(crate) fn is_cancelled(error: &anyhow::Error) -> bool {
    error.root_cause().to_string() == CANCELLED
}

static RUNTIME: LazyLock<io::Result<tokio::runtime::Runtime>> =
    LazyLock::new(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("http-transfer").enable_all().build());

/// When an exchange has to stop.
#[derive(Clone)]
pub(crate) struct Limits {
    pub cancel: Option<Arc<AtomicBool>>,
    pub deadline: Instant,
    pub timeout: Duration,
}

impl Limits {
    pub fn check(&self) -> Result<()> {
        if self.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(anyhow!(CANCELLED));
        }
        if Instant::now() >= self.deadline {
            return Err(anyhow!("Timed out ({} seconds)", self.timeout.as_secs_f32()));
        }
        Ok(())
    }

    /// Runs `work` on this thread until it is done or has to stop.
    pub fn run<T>(&self, work: impl Future<Output = T>) -> Result<T> {
        let runtime = RUNTIME.as_ref().map_err(|e| anyhow!("couldn't start the HTTP client: {e}"))?;
        runtime.block_on(async {
            let mut work = pin!(work);
            loop {
                self.check()?;
                let wait = POLL.min(self.deadline.saturating_duration_since(Instant::now()));
                if let Ok(done) = tokio::time::timeout(wait, &mut work).await {
                    return Ok(done);
                }
            }
        })
    }
}

/// Runs `work` in the background until it is done.
pub(crate) fn spawn_transfer(work: impl Future<Output = ()> + Send + 'static) -> Result<()> {
    let runtime = RUNTIME.as_ref().map_err(|e| anyhow!("couldn't start the HTTP client: {e}"))?;
    runtime.spawn(work);
    Ok(())
}

/// The answer's body for a blocking reader.
pub(crate) struct ResponseReader {
    pub response: reqwest::Response,
    pub chunk: Bytes,
    pub limits: Limits,
}

impl Read for ResponseReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.chunk.is_empty() {
            match self.limits.run(self.response.chunk()) {
                Ok(Ok(Some(chunk))) => self.chunk = chunk,
                Ok(Ok(None)) => return Ok(0),
                Ok(Err(error)) => return Err(io::Error::other(error)),
                Err(stopped) => return Err(io::Error::other(stopped.to_string())),
            }
        }
        let count = buffer.len().min(self.chunk.len());
        buffer[..count].copy_from_slice(&self.chunk.split_to(count));
        Ok(count)
    }
}

enum Piece {
    Bytes(Bytes),
    File { path: PathBuf, shown: String, len: u64 },
}

/// Reads its files while the connection takes the bytes, so a large upload is never in memory.
struct UploadBody {
    pieces: VecDeque<Piece>,
    open: Option<(File, String, u64)>,
    left: u64,
}

impl UploadBody {
    fn next_chunk(&mut self) -> io::Result<Option<Bytes>> {
        loop {
            if let Some((file, shown, left)) = &mut self.open {
                if *left == 0 {
                    self.open = None;
                    continue;
                }
                let mut chunk = vec![0; CHUNK.min(usize::try_from(*left).unwrap_or(CHUNK))];
                let read = file.read(&mut chunk)?;
                if read == 0 {
                    return Err(io::Error::other(format!("the file {shown} became shorter while it was sent")));
                }
                *left -= read as u64;
                chunk.truncate(read);
                return Ok(Some(chunk.into()));
            }
            match self.pieces.pop_front() {
                None => return Ok(None),
                Some(Piece::Bytes(bytes)) if bytes.is_empty() => {}
                Some(Piece::Bytes(bytes)) => return Ok(Some(bytes)),
                Some(Piece::File { path, shown, len }) => {
                    let file = File::open(path).map_err(|e| io::Error::other(format!("couldn't open the file {shown}: {e}")))?;
                    self.open = Some((file, shown, len));
                }
            }
        }
    }
}

impl Body for UploadBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        let chunk = self.next_chunk();
        if let Ok(Some(bytes)) = &chunk {
            self.left = self.left.saturating_sub(bytes.len() as u64);
        }
        Poll::Ready(chunk.map(|chunk| chunk.map(Frame::data)).transpose())
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}

fn opened_piece(file: &BodyFileRef) -> Result<Piece> {
    let opened = file.opened.as_ref().ok_or_else(|| anyhow!("the file {} was not opened", file.path))?;
    Ok(match &opened.small {
        Some(bytes) => Piece::Bytes(bytes.clone().into()),
        None => Piece::File { path: opened.path.clone(), shown: file.path.clone(), len: opened.len },
    })
}

/// A fresh body for one request; a redirect that repeats the body asks again.
pub(crate) fn body_of(payload: &RequestPayload) -> Result<reqwest::Body> {
    if let Some(bytes) = payload.in_memory() {
        return Ok(bytes.to_vec().into());
    }
    let pieces = payload.segments().into_iter().map(|segment| match segment {
        Segment::Bytes(bytes) => Ok(Piece::Bytes(bytes.into_owned().into())),
        Segment::File(file) => opened_piece(file),
    });
    Ok(reqwest::Body::wrap(UploadBody { pieces: pieces.collect::<Result<_>>()?, open: None, left: payload.len() }))
}
