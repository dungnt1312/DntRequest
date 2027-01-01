//! Dev-only screenshot mode (`REQ_STUDIO_CAPTURE=1`) so UI checks never disturb someone playing:
//! the main window is created hidden and unfocused, GPUI's deferred placement is never applied
//! (that only happens on `activate_window`), and we show it ourselves left of every monitor as a
//! no-activate tool window (no taskbar button, never takes focus, bottom of the z-order).
//! Capture it with `PrintWindow(PW_RENDERFULLCONTENT)`; global hotkeys are not registered.
//! `REQ_STUDIO_CAPTURE_SIZE=WxH` (physical px, default 1400x1000) sets the window size. Exports are written
//! to the folder `REQ_STUDIO_DEV_SAVE_DIR`: the save dialog of Windows would stand on the screen.

use gpui_kit::*;


/// Debug builds only: a stray `REQ_STUDIO_CAPTURE=1` in a user's environment must not turn the
/// release app into a hidden, hotkey-less window.
pub fn enabled() -> bool {
    cfg!(debug_assertions) && std::env::var("REQ_STUDIO_CAPTURE").is_ok_and(|v| v == "1")
}

/// Where to write an export: asked with the save dialog, or with `REQ_STUDIO_DEV_SAVE_DIR` while capturing.
pub fn pick_new_path(folder: &std::path::Path, name: &str, cx: &mut App) -> Task<Option<std::path::PathBuf>> {
    if enabled() {
        return Task::ready(std::env::var_os("REQ_STUDIO_DEV_SAVE_DIR").map(|dir| std::path::PathBuf::from(dir).join(name)));
    }
    let picked = cx.prompt_for_new_path(folder, Some(name));
    cx.background_spawn(async move { picked.await.ok()?.ok()? })
}

/// A file to read: asked with the file dialog, or `name` in `REQ_STUDIO_DEV_SAVE_DIR` while capturing.
pub fn pick_file(prompt: &'static str, name: &str, cx: &mut App) -> Task<Option<std::path::PathBuf>> {
    if enabled() {
        return Task::ready(std::env::var_os("REQ_STUDIO_DEV_SAVE_DIR").map(|dir| std::path::PathBuf::from(dir).join(name)));
    }
    let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(prompt.into()) });
    cx.background_spawn(async move { picked.await.ok()?.ok()??.into_iter().next() })
}

/// Window size in physical pixels from `REQ_STUDIO_CAPTURE_SIZE` ("1400x1800").
fn capture_size() -> (i32, i32) {
    std::env::var("REQ_STUDIO_CAPTURE_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
        })
        .filter(|&(w, h): &(i32, i32)| (400..=4000).contains(&w) && (300..=6000).contains(&h))
        .unwrap_or((1400, 1000))
}

/// Shows the (hidden) window off every screen without activating it. Done from a helper thread a
/// moment later: inside `open_window`'s callback GPUI still holds the window, so a synchronous
/// `WM_SIZE` would be dropped and the UI would render at the old size.
#[cfg(windows)]
pub fn show_offscreen(window: &Window) {
    show_offscreen_sized(window, Some(capture_size()));
}

/// Same for a secondary window (the pinned mini window): `None` keeps its own size.
#[cfg(windows)]
pub fn show_offscreen_sized(window: &Window, size: Option<(i32, i32)>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else { return };
    let hwnd_bits = raw.hwnd.get();
    std::thread::spawn(move || {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, HWND_BOTTOM, SWP_NOSIZE, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW,
            SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        let hwnd = HWND(hwnd_bits as *mut core::ffi::c_void);
        // SAFETY: the window lives until the process exits; we only change ex-style + position.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let ex = (ex & !(WS_EX_APPWINDOW.0 as isize)) | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            let mut rect = windows::Win32::Foundation::RECT::default();
            let _ = GetWindowRect(hwnd, &mut rect);
            let (width, height) = size.unwrap_or((rect.right - rect.left, rect.bottom - rect.top));
            let keep_size = if size.is_none() { SWP_NOSIZE } else { Default::default() };
            // Entirely left of the virtual desktop (all monitors), so nothing ever appears on screen.
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN) - width - 200;
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW | keep_size);
        }
    });
}

#[cfg(not(windows))]
pub fn show_offscreen(_window: &Window) {}

#[cfg(not(windows))]
pub fn show_offscreen_sized(_window: &Window, _size: Option<(i32, i32)>) {}
