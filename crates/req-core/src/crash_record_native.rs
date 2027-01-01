//! The Windows half of `crash_record`: the filter Windows asks when nobody handled an exception, and addresses as
//! `module+offset`. The filter runs in a broken process, maybe on the last pages of a stack that overflowed: it takes no
//! lock, allocates nothing, loads nothing and writes one line. Threads that Rust did not start have less stack left; an
//! overflow there may leave no line.

use crate::error_log::{crash_mark, log_file};
use std::ffi::c_void;
use std::fmt::Write as _;
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
struct ExceptionRecord {
    code: u32,
    flags: u32,
    inner: *const ExceptionRecord,
    address: *const u8,
}

#[repr(C)]
struct ExceptionPointers {
    record: *const ExceptionRecord,
    context: *const c_void,
}

#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}

type Filter = unsafe extern "system" fn(*const ExceptionPointers) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
    fn RtlPcToFileHeader(address: *const u8, base: *mut *const u8) -> *const u8;
    fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut *const u8, hash: *mut u32) -> u16;
    fn GetModuleHandleW(name: *const u16) -> *const u8;
    fn GetCurrentThreadId() -> u32;
    fn GetSystemTime(time: *mut SystemTime);
    fn CreateFileW(path: *const u16, access: u32, share: u32, security: *const c_void, how: u32, flags: u32, template: *const c_void) -> isize;
    fn WriteFile(file: isize, bytes: *const u8, count: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

const APPEND: u32 = 0x4;
const WRITE: u32 = 0x4000_0000;
const SHARE_ALL: u32 = 0x7;
const OPEN_OR_CREATE: u32 = 4;
const CREATE: u32 = 2;
const GO_ON_LOOKING: i32 = 0;

/// The log and the mark, ready for `CreateFileW`.
static FILES: OnceLock<(Vec<u16>, Vec<u16>)> = OnceLock::new();
static BEFORE: OnceLock<Option<Filter>> = OnceLock::new();

pub(crate) fn install() {
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect();
    let (Some(log), Some(mark)) = (log_file(), crash_mark()) else { return };
    if FILES.set((wide(&log), wide(&mark))).is_ok() {
        // SAFETY: the filter has the signature Windows asks for and is never unloaded.
        let _ = BEFORE.set(unsafe { SetUnhandledExceptionFilter(Some(on_crash)) });
    }
}

unsafe extern "system" fn on_crash(info: *const ExceptionPointers) -> i32 {
    static WRITTEN: AtomicBool = AtomicBool::new(false);
    // Once: a fault in here comes back here.
    if !WRITTEN.swap(true, Ordering::SeqCst)
        && let Some((log, mark)) = FILES.get()
    {
        // SAFETY: Windows gives a valid record; both paths end with a zero.
        unsafe {
            let record = &*(*info).record;
            let mut line = Line::default();
            let (mut time, place) = (SystemTime::default(), place_of(record.address));
            GetSystemTime(&mut time);
            let SystemTime { year, month, day, hour, minute, second, ms, .. } = time;
            let _ = writeln!(line, "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z crash 0x{:08X} at {place}, thread {}", record.code, GetCurrentThreadId());
            write_bytes(log, APPEND, OPEN_OR_CREATE, line.text());
            write_bytes(mark, WRITE, CREATE, b"");
        }
    }
    // SAFETY: as Windows would have called it.
    BEFORE.get().copied().flatten().map_or(GO_ON_LOOKING, |before| unsafe { before(info) })
}

/// SAFETY: `path` ends with a zero.
unsafe fn write_bytes(path: &[u16], access: u32, how: u32, bytes: &[u8]) {
    unsafe {
        let file = CreateFileW(path.as_ptr(), access, SHARE_ALL, null(), how, 0, null());
        if file != -1 {
            let mut written = 0;
            WriteFile(file, bytes.as_ptr(), bytes.len() as u32, &mut written, null_mut());
            CloseHandle(file as *mut c_void);
        }
    }
}

/// Text on the stack; what does not fit is cut off.
struct Line {
    bytes: [u8; 200],
    len: usize,
}

impl Default for Line {
    fn default() -> Self {
        Self { bytes: [0; 200], len: 0 }
    }
}

impl Line {
    fn text(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl std::fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        for byte in text.bytes().take(self.bytes.len() - self.len) {
            self.bytes[self.len] = byte;
            self.len += 1;
        }
        Ok(())
    }
}

/// Where code is: the name a module gives itself, and how far in.
pub(crate) struct Place {
    module: &'static [u8],
    offset: usize,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.module.iter().try_for_each(|byte| f.write_char(char::from(*byte)))?;
        write!(f, "+0x{:x}", self.offset)
    }
}

fn place_of(address: *const u8) -> Place {
    let mut base = null();
    // SAFETY: both calls only look the address up.
    let (found, own) = unsafe { (RtlPcToFileHeader(address, &mut base), GetModuleHandleW(null())) };
    if found.is_null() {
        // Made at run time, or a jump to nowhere.
        return Place { module: b"no module", offset: address as usize };
    }
    // SAFETY: `base` is the start of a loaded module.
    let module = if base == own { &b"ReqStudio.exe"[..] } else { unsafe { export_name(base) }.unwrap_or(b"unnamed module") };
    Place { module, offset: address as usize - base as usize }
}

/// The name in the export table ("PE Format" of Microsoft). `GetModuleFileNameW` would wait for the loader, which another
/// thread may hold for good, and its answer has the folders in it.
/// SAFETY: `base` is the start of a loaded module.
unsafe fn export_name(base: *const u8) -> Option<&'static [u8]> {
    let number = |at: usize| unsafe { base.add(at).cast::<u32>().read_unaligned() } as usize;
    let optional = number(0x3c) + 24;
    let (count, exports) = if number(optional) & 0xffff == 0x20b { (number(optional + 108), number(optional + 112)) } else { return None };
    if count == 0 || exports == 0 {
        return None;
    }
    let name = unsafe { base.add(number(exports + 12)) };
    let len = (0..64).take_while(|at| unsafe { *name.add(*at) }.is_ascii_graphic()).count();
    (len > 0).then(|| unsafe { std::slice::from_raw_parts(name, len) })
}

/// The calls that led here, the newest first.
pub(crate) fn stack() -> Vec<Place> {
    let mut frames = [null(); 40];
    // SAFETY: no more than the given number is written.
    let count = unsafe { RtlCaptureStackBackTrace(1, frames.len() as u32, frames.as_mut_ptr(), null_mut()) };
    frames[..usize::from(count)].iter().map(|address| place_of(*address)).collect()
}
