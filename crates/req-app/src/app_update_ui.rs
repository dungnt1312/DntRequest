//! Self-update in the app: a background check at start (at most every 6 h, `req_core::
//! app_update_check`), a small banner "Version X.Y.Z is available" under the top bar (Update / Notes / hide),
//! download progress on the banner, then swap the exe (`req_core::app_update_install`), start the
//! new one and quit. The new exe waits for this one to release the single-instance lock
//! (`single_instance_guard::UPDATED_FROM_ENV`) and deletes `<exe>.old` on start (`main`). With other windows of the
//! app open there is no update (`app_update_other_windows`).

use crate::app_assets::AppAssets;
use crate::app_root::AppRoot;
use crate::app_update_other_windows::{OthersOpen, require_only_window, same_data_arguments, take_turn};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use req_core::app_update_check::{UpdateCheck, UpdateInfo, check_for_update};
use req_core::app_update_download::Cancelled;
use req_core::app_update_exe_file::VerifiedExe;
use req_core::app_update_install::{discard_download, download_update, roll_back, swap_in};
use req_core::app_update_source::UpdateServers;
use req_core::app_update_state::UpdateState;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default)]
pub(crate) enum UpdateStatus {
    #[default]
    Idle,
    Available(UpdateInfo),
    /// Offered, and tried while other windows were open.
    OthersOpen { info: UpdateInfo, others: OthersOpen },
    Downloading { info: UpdateInfo, done: u64, total: u64 },
    Failed { info: UpdateInfo, message: String },
    /// A newer release exists but the app cannot install it (no portable exe / .sha256).
    NotInstallable { version: String, notes_url: String },
    /// The new exe was started; this one is quitting.
    Restarting,
}

#[derive(Default)]
pub(crate) struct AppUpdate {
    pub(crate) status: UpdateStatus,
    checking: bool,
    /// Set to stop the running download (Cancel button, window close).
    cancel: Arc<AtomicBool>,
}

enum DownloadMsg {
    Progress(u64, u64),
    /// Download, swap and start of the new exe are all finished (or failed).
    Done(anyhow::Result<()>),
}

impl AppRoot {
    /// Automatic (`manual` = false: only when due) or "Check now" check. A failure is no more than a note in Settings > About.
    /// Debug builds never check on their own (they are not release exes).
    pub(crate) fn start_update_check(&mut self, manual: bool, cx: &mut Context<Self>) {
        let now = req_core::app_paths::now_ms();
        if let Some(info) = offer_to_show() {
            self.update.status = UpdateStatus::Available(info);
        }
        let state = UpdateState::load();
        if self.update.checking || (!manual && cfg!(debug_assertions)) {
            return;
        }
        let Some(request) = state.check_request(manual, now, CURRENT_VERSION) else {
            // Rate-limit friendliness: at most one manual check a minute.
            if manual && state.has_source() {
                let note = format!("Just checked — try again in {} seconds.", state.manual_check_wait_ms(now).div_ceil(1000));
                self.settings.update(cx, |view, cx| view.set_update_note(Some((note.into(), true)), cx));
            }
            return;
        };
        if manual {
            UpdateState::change(|state| state.last_manual_check_ms = now);
        }
        self.update.checking = true;
        let asked = state.source.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { check_for_update(&UpdateServers::github(), &request, CURRENT_VERSION) }).await;
            this.update(cx, |root, cx| {
                root.update.checking = false;
                // Another source was saved meanwhile, or none: the answer is about the old one.
                if UpdateState::load().source != asked {
                    return;
                }
                // Stamp only a successful check; after an error the next auto check comes sooner.
                let state = UpdateState::change(|state| {
                    if state.source == asked {
                        state.mark_checked(now, result.is_ok());
                        if let Ok((_, etag)) = &result {
                            state.remember_etag(CURRENT_VERSION, etag.clone());
                        }
                    }
                });
                let result = result.map(|(check, _)| check);
                let failure: Option<SharedString> = result.as_ref().err().map(|err| format!("Couldn't check for updates: {err}.").into());
                let failed = failure.is_some();
                let note: Option<(SharedString, bool)> = match result {
                    Ok(UpdateCheck::Available(info)) => {
                        let note = format!("Version {} is available — see the banner above.", info.version);
                        // A manual check shows even a version the owner hid before.
                        if manual || !state.is_dismissed(&info.version) {
                            if matches!(root.update.status, UpdateStatus::Idle | UpdateStatus::Available(_) | UpdateStatus::OthersOpen { .. }) {
                                root.update.status = UpdateStatus::Available(info);
                            }
                        }
                        Some((note.into(), true))
                    }
                    Ok(UpdateCheck::NotInstallable { version, notes_url }) => {
                        let note = format!("Version {version} is available but can't be installed automatically yet — download it at {notes_url}");
                        if (manual || !state.is_dismissed(&version)) && matches!(root.update.status, UpdateStatus::Idle | UpdateStatus::NotInstallable { .. }) {
                            root.update.status = UpdateStatus::NotInstallable { version, notes_url };
                        }
                        Some((note.into(), false))
                    }
                    Ok(UpdateCheck::UpToDate) => Some((format!("You're on the latest version (v{CURRENT_VERSION}).").into(), true)),
                    Err(_) => failure.clone().map(|text| (text, false)),
                };
                root.settings.update(cx, |view, cx| {
                    view.set_update_failure(failure);
                    if manual || failed {
                        view.set_update_note(note, cx);
                    }
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn set_auto_update(&mut self, on: bool) {
        UpdateState::change(|state| state.auto_check = on);
    }

    /// Settings saved another source, or none: an offer or a running download of the old one ends.
    pub(crate) fn update_source_changed(&mut self, cx: &mut Context<Self>) {
        self.update.cancel.store(true, Ordering::Relaxed);
        if !matches!(self.update.status, UpdateStatus::Restarting) {
            self.update.status = UpdateStatus::Idle;
        }
        self.settings.update(cx, |view, _| view.set_update_failure(None));
        cx.notify();
    }

    fn dismiss_update(&mut self, cx: &mut Context<Self>) {
        // Only an offered version is remembered as dismissed; closing a failed attempt must not
        // hide that version for good.
        let dismissed = match &self.update.status {
            UpdateStatus::Available(info) | UpdateStatus::OthersOpen { info, .. } => Some(info.version.clone()),
            UpdateStatus::NotInstallable { version, .. } => Some(version.clone()),
            _ => None,
        };
        if let Some(version) = dismissed {
            UpdateState::change(|state| state.dismissed_version = Some(version));
        }
        self.update.status = UpdateStatus::Idle;
        cx.notify();
    }

    /// Stops a running download and removes its partial `<exe>.new`. Called when the window closes.
    pub(crate) fn cancel_update_download(&mut self) {
        if matches!(self.update.status, UpdateStatus::Downloading { .. }) {
            self.update.cancel.store(true, Ordering::Relaxed);
            if let Ok(exe) = std::env::current_exe() {
                discard_download(&exe);
            }
        }
    }

    /// Downloads + verifies, swaps the exe, starts the new one and quits. Any failure leaves the
    /// running exe in place and shows the error on the banner (with "Retry").
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let info = match &self.update.status {
            UpdateStatus::Available(info) | UpdateStatus::OthersOpen { info, .. } | UpdateStatus::Failed { info, .. } => info.clone(),
            _ => return,
        };
        if let Err(others) = require_only_window() {
            req_core::error_log::note_error("no update while other windows are open", &others);
            self.update.status = UpdateStatus::OthersOpen { info, others };
            return cx.notify();
        }
        // Nothing is asked of a repository that is no longer the source.
        if UpdateState::load().source != info.source {
            self.update.status = UpdateStatus::Idle;
            cx.notify();
            return;
        }
        if cfg!(debug_assertions) {
            self.update.status = UpdateStatus::Failed { info, message: "debug builds don't update themselves (release builds only)".into() };
            cx.notify();
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(err) => {
                self.update.status = UpdateStatus::Failed { info, message: format!("couldn't find the running exe: {err}") };
                cx.notify();
                return;
            }
        };
        let turn = match take_turn(&exe) {
            Ok(turn) => turn,
            Err(err) => {
                self.update.status = UpdateStatus::Failed { info, message: format!("{err:#}") };
                return cx.notify();
            }
        };
        self.update.status = UpdateStatus::Downloading { info: info.clone(), done: 0, total: info.exe_size };
        cx.notify();
        let (tx, rx) = async_channel::unbounded::<DownloadMsg>();
        let job_info = info.clone();
        let job_exe = exe.clone();
        self.update.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.update.cancel.clone();
        // Download, swap and start of the new exe all run off the UI thread (an AV scan of the
        // new exe can take seconds).
        std::thread::spawn(move || {
            let mut report = |done, total| {
                let _ = tx.send_blocking(DownloadMsg::Progress(done, total));
            };
            let result = download_update(&job_info, &job_exe, CURRENT_VERSION, &cancel, &mut report).and_then(|new_exe| swap_and_restart(&job_exe, new_exe));
            // Before the answer, so that "Retry" finds the turn free.
            if result.is_ok() { turn.keep_until_exit() } else { drop(turn) }
            let _ = tx.send_blocking(DownloadMsg::Done(result));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                let finished = matches!(msg, DownloadMsg::Done(_));
                this.update(cx, |root, cx| {
                    match msg {
                        DownloadMsg::Progress(done, total) => {
                            if let UpdateStatus::Downloading { done: d, total: t, .. } = &mut root.update.status {
                                (*d, *t) = (done, total);
                            }
                        }
                        DownloadMsg::Done(Ok(())) => {
                            root.update.status = UpdateStatus::Restarting;
                            cx.quit();
                        }
                        // The source was changed meanwhile: the offer is gone.
                        DownloadMsg::Done(Err(_)) if !matches!(root.update.status, UpdateStatus::Downloading { .. }) => {}
                        // Cancelled by the user: back to the offer.
                        DownloadMsg::Done(Err(err)) if err.is::<Cancelled>() => root.update.status = UpdateStatus::Available(info.clone()),
                        DownloadMsg::Done(Err(err)) if err.is::<OthersOpen>() => {
                            let others = err.downcast().unwrap_or(OthersOpen(Vec::new()));
                            root.update.status = UpdateStatus::OthersOpen { info: info.clone(), others };
                        }
                        DownloadMsg::Done(Err(err)) => root.update.status = UpdateStatus::Failed { info: info.clone(), message: format!("{err:#}") },
                    }
                    cx.notify();
                })
                .ok();
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    /// Room the banner takes, about: its text may wrap.
    pub(crate) fn update_banner_height(&self) -> f32 {
        if matches!(self.update.status, UpdateStatus::Idle) { 0. } else { 52. }
    }

    /// The banner under the top bar while an update is offered / downloading / failed.
    pub(crate) fn render_update_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let tk = tokens(cx);
        let (text, info): (String, Option<&UpdateInfo>) = match &self.update.status {
            UpdateStatus::Idle => return None,
            UpdateStatus::Available(info) => (format!("Version {} is available (you have v{CURRENT_VERSION}).", info.version), Some(info)),
            UpdateStatus::OthersOpen { info, others } => (format!("Version {} is available. {others}", info.version), Some(info)),
            UpdateStatus::Downloading { info, done, total } => {
                let pct = if *total > 0 { (*done * 100 / *total).min(100) } else { 0 };
                (format!("Downloading v{}… {pct}% ({:.1} / {:.1} MB)", info.version, *done as f64 / 1e6, *total as f64 / 1e6), None)
            }
            UpdateStatus::Failed { info, message } => (format!("Update to v{} failed: {message}", info.version), Some(info)),
            UpdateStatus::NotInstallable { version, .. } => (format!("Version {version} is available but can't be installed automatically yet — download it from the release page."), None),
            UpdateStatus::Restarting => ("Restarting into the new version…".into(), None),
        };
        let downloading = matches!(self.update.status, UpdateStatus::Downloading { .. });
        let not_installable_notes = match &self.update.status {
            UpdateStatus::NotInstallable { notes_url, .. } => Some(notes_url.clone()),
            _ => None,
        };
        let failed = matches!(self.update.status, UpdateStatus::Failed { .. });
        let mut bar = h_flex()
            .flex_none()
            .gap(space::MD)
            .items_center()
            .mx(space::XL)
            .mt(space::MD)
            .px(space::LG)
            .py(space::SM)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(if failed { tk.danger } else { tk.fb_blue })
            .bg(tk.surface_raised)
            .text_size(px(text_size::caption()))
            .child(button_icon(if failed { "alert-circle" } else { "download" }, icon::MD))
            .child(div().flex_1().min_w_0().child(text));
        if let Some(info) = info {
            let notes = info.notes_url.clone();
            bar = bar
                .when(!notes.is_empty(), |d| {
                    d.child(ui_button("update-notes", ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).child("Release notes").on_click(move |_, _, cx| cx.open_url(&notes)))
                })
                .child(
                    ui_button("update-install", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx)
                        .child(if failed { "Retry" } else { "Update" })
                        .on_click(cx.listener(|root, _, _, cx| root.install_update(cx))),
                )
                .child(ui_icon_button("update-dismiss", "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(|root, _, _, cx| root.dismiss_update(cx))));
        }
        if let Some(notes) = not_installable_notes {
            bar = bar
                .when(!notes.is_empty(), |d| {
                    d.child(ui_button("update-notes", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx).child("Open release page").on_click(move |_, _, cx| cx.open_url(&notes)))
                })
                .child(ui_icon_button("update-dismiss", "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(|root, _, _, cx| root.dismiss_update(cx))));
        }
        if downloading {
            bar = bar.child(
                ui_button("update-cancel", ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
                    .child("Cancel")
                    .on_click(cx.listener(|root, _, _, _| root.update.cancel.store(true, Ordering::Relaxed))),
            );
        }
        Some(bar)
    }
}

/// `--self-check` (run by the old build on a freshly downloaded exe before it is swapped in):
/// no window, no single-instance lock; proves the exe starts and its embedded resources load.
/// Exit code 0 = healthy.
pub fn run_self_check() -> ! {
    let embedded_ok = AppAssets.load("icons/app/search.svg").is_ok_and(|asset| asset.is_some_and(|bytes| !bytes.is_empty()));
    let exe_ok = std::env::current_exe().is_ok();
    std::process::exit(if embedded_ok && exe_ok { 0 } else { 1 });
}

/// Dev aid (screenshots): `REQ_STUDIO_OFFER_UPDATE=1` shows the banner of a version there is not. Debug builds install none.
fn offer_to_show() -> Option<UpdateInfo> {
    let wanted = cfg!(debug_assertions) && std::env::var("REQ_STUDIO_OFFER_UPDATE").is_ok_and(|v| v == "1");
    wanted.then(|| UpdateInfo { source: String::new(), version: "99.0.0".into(), notes_url: String::new(), exe_name: String::new(), exe_url: String::new(), exe_size: 0, sha256_url: String::new() })
}

/// Puts the new exe in place and starts it with the same data; on any failure the running exe is back in place.
fn swap_and_restart(exe: &std::path::Path, new_exe: VerifiedExe) -> anyhow::Result<()> {
    // One may have been opened during the download.
    if let Err(others) = require_only_window() {
        drop(new_exe); // it keeps the file from being deleted
        discard_download(exe);
        return Err(others.into());
    }
    swap_in(exe, new_exe)?;
    let started = std::process::Command::new(exe).args(same_data_arguments()).env(crate::single_instance_guard::UPDATED_FROM_ENV, std::process::id().to_string()).spawn();
    if let Err(err) = started {
        // Keep the spawn error as the headline even when the restore also fails.
        return Err(match roll_back(exe) {
            Ok(()) => anyhow::Error::new(err).context("couldn't open the new version (the old one was restored)"),
            Err(restore) => anyhow::Error::new(err).context(format!("couldn't open the new version and couldn't restore the old one: {restore:#}")),
        });
    }
    Ok(())
}
