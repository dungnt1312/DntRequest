//! Embeds the app icon (resources/app-icon.ico, resource ID 1) and the version of Cargo.toml into the Windows exe, and says where
//! Windows may look for the DLLs it imports.

fn main() {
    // The DLLs the exe imports are loaded from System32 only (LOAD_LIBRARY_SEARCH_SYSTEM32), not from the folder of the exe,
    // which may be Downloads. Works on Windows 10 version 1607 (RS1) and newer; older ones ignore it:
    // https://learn.microsoft.com/cpp/build/reference/dependentloadflag
    // What is loaded later is the business of src/system_dll_search.rs.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    println!("cargo:rerun-if-changed=resources/app-icon.rc");
    println!("cargo:rerun-if-changed=resources/app-icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Cargo compiles this script again when the version changes: `env!` is read by its compiler.
        let version = [concat!("APP_MAJOR=", env!("CARGO_PKG_VERSION_MAJOR")), concat!("APP_MINOR=", env!("CARGO_PKG_VERSION_MINOR")), concat!("APP_PATCH=", env!("CARGO_PKG_VERSION_PATCH"))];
        embed_resource::compile("resources/app-icon.rc", version).manifest_optional().expect("compile app-icon.rc");
    }
}
