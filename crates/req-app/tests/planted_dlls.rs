//! R4-5: a DLL beside the portable exe that is called like one of Windows is not loaded.
#![cfg(all(windows, target_env = "msvc"))]

use req_core::app_update_install::self_check;
use std::path::Path;

const LOAD_LIBRARY_SEARCH_SYSTEM32: u16 = 0x800;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetErrorMode(mode: u32) -> u32;
}

fn number(bytes: &[u8], at: usize, len: usize) -> usize {
    bytes[at..at + len].iter().rev().fold(0, |sum, byte| sum << 8 | usize::from(*byte))
}

/// A 64-bit exe: where things are in the file (the format is in Microsoft's "PE Format").
struct Exe {
    bytes: Vec<u8>,
    optional_header: usize,
}

impl Exe {
    fn read(path: &Path) -> Self {
        let bytes = std::fs::read(path).unwrap();
        let optional_header = number(&bytes, 0x3c, 4) + 24;
        assert_eq!(number(&bytes, optional_header, 2), 0x20b, "PE32+");
        Self { bytes, optional_header }
    }

    fn offset(&self, address: usize) -> usize {
        let count = number(&self.bytes, self.optional_header - 18, 2);
        let sections = self.optional_header + number(&self.bytes, self.optional_header - 4, 2);
        let field = |section: usize, at: usize| number(&self.bytes, sections + 40 * section + at, 4);
        let section = (0..count).find(|&s| (field(s, 12)..field(s, 12) + field(s, 16)).contains(&address)).unwrap();
        address - field(section, 12) + field(section, 20)
    }

    /// Data directory `index`: 1 = imports, 10 = load configuration.
    fn directory(&self, index: usize) -> usize {
        self.offset(number(&self.bytes, self.optional_header + 112 + 8 * index, 4))
    }

    fn imports(&self) -> Vec<String> {
        let first = self.directory(1);
        let names = (0..).map(|at| number(&self.bytes, first + 20 * at + 12, 4)).take_while(|name| *name != 0);
        names.map(|name| self.bytes[self.offset(name)..].iter().take_while(|byte| **byte != 0).map(|byte| char::from(*byte)).collect()).collect()
    }
}

#[test]
fn imports_are_searched_in_the_windows_folder_only() {
    let exe = Exe::read(Path::new(env!("CARGO_BIN_EXE_ReqStudio")));
    // IMAGE_LOAD_CONFIG_DIRECTORY64.DependentLoadFlags
    assert_eq!(number(&exe.bytes, exe.directory(10) + 0x4e, 2), usize::from(LOAD_LIBRARY_SEARCH_SYSTEM32));
}

#[test]
fn the_exe_starts_beside_planted_dlls() {
    let dir = std::env::temp_dir().join(format!("req-planted-dlls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("ReqStudio.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_ReqStudio"), &exe).unwrap();
    let imports = Exe::read(&exe).imports();
    assert!(imports.iter().any(|name| name.eq_ignore_ascii_case("dwmapi.dll")), "{imports:?}");
    // Windows ends a program that loads one of these. `api-ms-win-*` are names without a file.
    for name in imports.iter().map(String::as_str).chain(["version.dll"]).filter(|name| !name.starts_with("api-ms-")) {
        std::fs::write(dir.join(name), b"not a DLL").unwrap();
    }
    // SAFETY: takes flags only. The program inherits it: an error ends it instead of showing a message box.
    unsafe { SetErrorMode(0x8003) };
    let started = self_check(&exe);
    let _ = std::fs::remove_dir_all(&dir);
    started.unwrap();
}