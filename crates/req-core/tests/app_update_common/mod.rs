//! Local servers that stand for GitHub and its download host, and real Windows exes with a chosen version.
#![allow(dead_code)]

use req_core::app_update_check::UpdateInfo;
use req_core::app_update_source::UpdateServers;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SOURCE: &str = "someone/DntRequest";
pub const TAG: &str = "v9.9.9";
pub const EXE: &str = "DntRequest-v9.9.9-portable.exe";

pub fn temp_dir(tag: &str) -> std::path::PathBuf {
    // Unique per call: tests run in parallel and several use the same tag.
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("req-update-{tag}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// What a path answers.
#[derive(Clone)]
pub enum Reply {
    Text(u16, Vec<u8>),
    /// 200 with an ETag, 304 to a request that names it.
    Tagged(&'static str, Vec<u8>),
    Redirect(String),
    /// Bytes without end and without a length; what was sent is counted in `Server::sent`.
    Endless,
    /// One byte every 100 ms.
    Drip,
    File(Arc<Vec<u8>>, Arc<Mutex<Vec<Behavior>>>),
}

/// How a `File` answers one request, consumed in order; `Normal` afterwards.
#[derive(Clone, Copy, PartialEq)]
pub enum Behavior {
    /// Honours `Range` (206) like GitHub's CDN.
    Normal,
    /// Sends `n` body bytes of the requested range, then the connection breaks.
    DropAfter(usize),
    /// Sends `n` body bytes, then goes silent for `secs` seconds.
    StallAfter(usize, u64),
    /// Ignores `Range` and answers 200 with the whole file.
    IgnoreRange,
}

pub struct Seen {
    pub path: String,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }
}

pub struct Server {
    pub base: String,
    pub seen: Arc<Mutex<Vec<Seen>>>,
    pub sent: Arc<AtomicU64>,
    replies: Arc<Mutex<HashMap<String, Reply>>>,
}

impl Server {
    pub fn start() -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let this = Self { base, seen: Default::default(), sent: Default::default(), replies: Default::default() };
        let (seen, sent, replies) = (this.seen.clone(), this.sent.clone(), this.replies.clone());
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let headers = request.headers().iter().map(|h| (h.field.as_str().as_str().to_ascii_lowercase(), h.value.to_string())).collect();
                seen.lock().unwrap().push(Seen { path: request.url().to_string(), headers });
                let reply = replies.lock().unwrap().get(request.url().split('?').next().unwrap()).cloned();
                let sent = sent.clone();
                // One thread per request: a stalled response must not block the next one.
                std::thread::spawn(move || answer(request, reply.unwrap_or(Reply::Text(404, Vec::new())), sent));
            }
        });
        this
    }

    pub fn set(&self, path: &str, reply: Reply) {
        self.replies.lock().unwrap().insert(path.to_string(), reply);
    }

    pub fn requests(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

fn answer(request: tiny_http::Request, reply: Reply, sent: Arc<AtomicU64>) {
    use tiny_http::{Response, StatusCode};
    let asked = |name: &'static str| request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.to_string());
    let _ = match reply {
        Reply::Text(status, body) => request.respond(Response::from_data(body).with_status_code(status)),
        Reply::Tagged(tag, _) if asked("If-None-Match").as_deref() == Some(tag) => request.respond(Response::empty(304)),
        Reply::Tagged(tag, body) => request.respond(Response::from_data(body).with_header(header("ETag", tag))),
        Reply::Redirect(to) => request.respond(Response::empty(302).with_header(header("Location", &to))),
        Reply::Endless => request.respond(Response::new(StatusCode(200), vec![], Flood { sent, pause: Duration::ZERO, size: usize::MAX }, None, None)),
        Reply::Drip => request.respond(Response::new(StatusCode(200), vec![], Flood { sent, pause: Duration::from_millis(100), size: 1 }, Some(10_000), None).with_chunked_threshold(usize::MAX)),
        Reply::File(bytes, script) => {
            let behavior = { let mut script = script.lock().unwrap(); if script.is_empty() { Behavior::Normal } else { script.remove(0) } };
            let from = asked("Range").and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse::<usize>().ok()).filter(|_| behavior != Behavior::IgnoreRange).unwrap_or(0);
            let slice = &bytes[from..];
            let (send, then) = match behavior {
                Behavior::DropAfter(n) => (n.min(slice.len()), Some(0)),
                Behavior::StallAfter(n, secs) => (n.min(slice.len()), Some(secs)),
                _ => (slice.len(), None),
            };
            let headers = if from > 0 { vec![header("Content-Range", &format!("bytes {from}-{}/{}", bytes.len() - 1, bytes.len()))] } else { vec![] };
            let body = Scripted { data: Cursor::new(slice[..send].to_vec()), then };
            request.respond(Response::new(StatusCode(if from > 0 { 206 } else { 200 }), headers, body, Some(slice.len()), None).with_chunked_threshold(usize::MAX))
        }
    };
}

/// `data`, then the end, or after `then` seconds a broken connection.
struct Scripted {
    data: Cursor<Vec<u8>>,
    then: Option<u64>,
}

impl Read for Scripted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.data.read(buf)?;
        match self.then {
            Some(secs) if n == 0 => {
                std::thread::sleep(Duration::from_secs(secs));
                Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "scripted drop"))
            }
            _ => Ok(n),
        }
    }
}

struct Flood {
    sent: Arc<AtomicU64>,
    pause: Duration,
    size: usize,
}

impl Read for Flood {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(self.pause);
        let n = buf.len().min(self.size);
        buf[..n].fill(b' ');
        self.sent.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// GitHub and its download host with release `TAG` of `SOURCE`: the exe and its checksum are redirected like there.
pub struct Release {
    pub github: Server,
    pub cdn: Server,
}

pub fn asset_path(name: &str) -> String {
    format!("/{SOURCE}/releases/download/{TAG}/{name}")
}

impl Release {
    pub fn start(exe: &Arc<Vec<u8>>, script: Vec<Behavior>) -> Self {
        let this = Self { github: Server::start(), cdn: Server::start() };
        for (name, blob) in [(EXE.to_string(), "/blob/exe"), (format!("{EXE}.sha256"), "/blob/sha256")] {
            this.github.set(&asset_path(&name), Reply::Redirect(format!("{}{blob}", this.cdn.base)));
        }
        this.cdn.set("/blob/exe", Reply::File(exe.clone(), Arc::new(Mutex::new(script))));
        this.set_checksum(format!("{}  {EXE}\n", sha256_hex(exe).to_uppercase()).as_bytes());
        this.set_list(exe.len() as u64);
        this
    }

    pub fn set_checksum(&self, text: &[u8]) {
        self.cdn.set("/blob/sha256", Reply::Text(200, text.to_vec()));
    }

    /// The release list, with `size` as the size of the exe.
    pub fn set_list(&self, size: u64) {
        let asset = |name: &str, size: u64| serde_json::json!({ "name": name, "size": size, "browser_download_url": format!("{}{}", self.github.base, asset_path(name)) });
        let list = serde_json::json!([{ "tag_name": TAG, "html_url": "https://evil.test/", "body": "notes", "assets": [asset(EXE, size), asset(&format!("{EXE}.sha256"), 99)] }]);
        self.github.set(&format!("/repos/{SOURCE}/releases"), Reply::Text(200, list.to_string().into_bytes()));
    }

    pub fn servers(&self) -> UpdateServers {
        UpdateServers::for_tests(&self.github.base, &self.cdn.base)
    }

    pub fn info(&self, size: usize) -> UpdateInfo {
        UpdateInfo {
            source: SOURCE.into(),
            version: TAG[1..].into(),
            notes_url: String::new(),
            exe_name: EXE.into(),
            exe_url: format!("{}{}", self.github.base, asset_path(EXE)),
            exe_size: size as u64,
            sha256_url: format!("{}{}.sha256", self.github.base, asset_path(EXE)),
        }
    }

    /// The `Range` header of each request for the exe that reached the download host.
    pub fn exe_ranges(&self) -> Vec<Option<String>> {
        self.cdn.seen.lock().unwrap().iter().filter(|r| r.path == "/blob/exe").map(|r| r.header("range").map(str::to_owned)).collect()
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let dir = temp_dir("hash");
    std::fs::write(dir.join("f"), bytes).unwrap();
    let hex = req_core::app_update_exe_file::sha256_of(&mut std::fs::File::open(dir.join("f")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    hex
}

/// A program of Windows whose version resource says `version`, followed by bytes that differ from position to
/// position (a resume at the wrong place changes the hash). At least 300 000 bytes.
pub fn exe_with_version(version: [u16; 4]) -> Arc<Vec<u8>> {
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("hostname.exe");
    let mut bytes = std::fs::read(system).unwrap();
    // VS_FIXEDFILEINFO: signature, structure version, file version (high, low).
    let at = bytes.windows(4).position(|w| w == 0xFEEF_04BDu32.to_le_bytes()).expect("a version resource") + 8;
    let [a, b, c, d] = version.map(u32::from);
    bytes[at..at + 4].copy_from_slice(&(a << 16 | b).to_le_bytes());
    bytes[at + 4..at + 8].copy_from_slice(&(c << 16 | d).to_le_bytes());
    bytes.extend((0..300_000u32).map(|i| (i % 251) as u8));
    Arc::new(bytes)
}
