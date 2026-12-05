//! Launcher self-update, on top of Tauri's updater plugin.
//!
//! The plugin reads a manifest (`latest.json`), downloads the update archive it lists and checks its
//! signature against the public key in `tauri.conf.json` before replacing the app.
//! `scripts/release-launcher.sh` builds and signs the archive, and Alboria-Studio/release-tools
//! publishes it with the manifest.
//!
//! Which manifest, and which version, follows the update channel (alboria-notes:
//! release-channels.md, and `update_channel.rs`, which decides): every launcher reads the release
//! manifest, the endpoint in `tauri.conf.json`; one whose player turned Testing builds on with a
//! tester account also reads the testing manifest ([`TESTING_MANIFEST`]) and takes the higher
//! version. A test build back on the release channel goes to the latest release even when it is
//! lower. The check keeps the update it found ([`FoundUpdate`]), and installing installs that one,
//! so what the player was shown is what gets installed.
//!
//! How an update looks (alboria-notes: launcher-updates.md, the same for every Alboria launcher):
//! the interface looks for one every few minutes and when the window comes to the front, and starts
//! it on its own once the game is closed. The main window then closes and a small window of its own
//! (`update.html`, 560 × 400, not resizable) shows the steps: download, signature, install, restart
//! and, in the new launcher, preparing the game from the new player kit. A file in the app's data
//! folder (`update-pending.json`) carries the update across the restart; the new launcher opens the
//! update window again at once, the interface rebuilds the game when it needs to, and
//! `finish_update` closes the window and shows the main one.
//!
//! The game runtime is not downloaded: it is built on the player's machine from their own copy of
//! the game. A new launcher brings a new player kit, and the builder then rebuilds or relinks the
//! runtime from it (`builder.rs`).

use std::path::PathBuf;
use std::sync::Mutex;

use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::release_notes;
use crate::update_channel::{self, Channel, Manifest};

/// Event carrying the download progress of an update.
pub const PROGRESS_EVENT: &str = "update-progress";
/// Event carrying the step an update is at (`UpdatePhase`).
pub const PHASE_EVENT: &str = "update-phase";
/// The update window's label and page.
const WINDOW: &str = "update";
const PAGE: &str = "update.html";
/// Its fixed size, in logical pixels.
const WINDOW_SIZE: (f64, f64) = (560.0, 400.0);
/// How long the start's check may keep the main window hidden at most: if the interface never ends
/// it (it failed to load), the launcher shows itself anyway.
const CHECK_GIVE_UP: std::time::Duration = std::time::Duration::from_secs(45);
/// The file that carries an update across the launcher's restart.
const PENDING_FILE: &str = "update-pending.json";
/// The testing channel's manifest, beside the release one (`plugins.updater.endpoints` in
/// `tauri.conf.json`) on the download host.
const TESTING_MANIFEST: &str = "https://updates.alboria.org/launcher-updates/testing/latest.json";
/// Development only: a version to pretend is published, to try the update window
/// (`AZURA_SIMULATE_UPDATE=0.7.0`). Nothing is downloaded or installed.
const SIMULATE_ENV: &str = "AZURA_SIMULATE_UPDATE";

/// A newer launcher version, sent to the interface as JSON.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    /// The notes' list items (`release_notes::list_items`), for the question's "What's new".
    pub items: Vec<String>,
}

impl UpdateInfo {
    fn new(version: String, current_version: String, notes: Option<String>) -> Self {
        let items = release_notes::list_items(notes.as_deref().unwrap_or(""));
        Self { version, current_version, notes, items }
    }
}

/// Bytes downloaded so far and the total, when the server reports it.
#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// The steps of an update, in order, as the update window names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    /// As the launcher starts: the window says it is looking for a newer version, and the main
    /// window waits hidden until the look ends (`end_check`).
    Check,
    Download,
    Verify,
    Install,
    Restart,
    /// In the new launcher: the game is prepared from the new player kit.
    Game,
}

/// An update under way, from the version that had it to the one it brings, with its notes (the
/// list items of its changelog section) and the step it is at.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingUpdate {
    pub from: String,
    pub to: String,
    pub notes: Vec<String>,
    pub phase: UpdatePhase,
}

/// The update the update window shows, if any.
#[derive(Default)]
pub struct UpdateState(Mutex<Option<PendingUpdate>>);

impl UpdateState {
    pub fn get(&self) -> Option<PendingUpdate> {
        self.0.lock().ok().and_then(|pending| pending.clone())
    }

    fn set(&self, value: Option<PendingUpdate>) {
        if let Ok(mut pending) = self.0.lock() {
            *pending = value;
        }
    }
}

/// The update the last check found, if any: installing installs this one, so the version the
/// interface showed is the version installed even if a manifest changed in between.
#[derive(Default)]
pub struct FoundUpdate(Mutex<Option<Update>>);

impl FoundUpdate {
    fn get(&self) -> Option<Update> {
        self.0.lock().ok().and_then(|found| found.clone())
    }

    fn set(&self, value: Option<Update>) {
        if let Ok(mut found) = self.0.lock() {
            *found = value;
        }
    }
}

/// The version to pretend is published, in a development launcher with AZURA_SIMULATE_UPDATE set.
fn simulated_version() -> Option<String> {
    if !cfg!(feature = "dev") {
        return None;
    }
    std::env::var(SIMULATE_ENV).ok().filter(|version| !version.trim().is_empty())
}

fn pending_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join(PENDING_FILE))
}

/// Asks the update endpoint for a newer version. `Ok(None)` means the launcher is up to date. An
/// unreachable endpoint (offline) is an `Err`, which the interface treats as "no update" without
/// bothering the user.
pub async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    if let Some(version) = simulated_version() {
        // Once the simulated update "installed", the launcher is up to date.
        if app.state::<UpdateState>().get().is_some() || pending_file(app).is_ok_and(|file| file.exists()) {
            return Ok(None);
        }
        return Ok(Some(UpdateInfo::new(
            version,
            app.package_info().version.to_string(),
            Some("- A simulated update.\n- Nothing is downloaded or installed.".to_owned()),
        )));
    }
    // The development launcher never updates itself: an update would turn it into the published one.
    if cfg!(feature = "dev") {
        return Ok(None);
    }
    let update = find_update(app).await?;
    app.state::<FoundUpdate>().set(update.clone());
    Ok(update.map(|update| UpdateInfo::new(update.version.clone(), update.current_version.clone(), update.body.clone())))
}

/// The channel this launcher is on, from `launcher.toml` (Testing builds and the account's tester
/// flag). Settings that cannot be read mean the release channel.
fn channel(app: &AppHandle) -> Channel {
    match crate::settings_paths(app).and_then(|paths| paths.testing_channel()) {
        Ok(true) => Channel::Testing,
        Ok(false) => Channel::Release,
        Err(error) => {
            log::warn!("The update channel could not be read, using the release channel: {error}");
            Channel::Release
        }
    }
}

/// Reads one manifest. The plugin's own comparison (newer only) is turned off so that every
/// manifest gives its update, whatever its version: `update_channel::choose` decides. `Ok(None)`
/// only when the host answers that there is nothing (204).
async fn read_manifest(app: &AppHandle, manifest: Manifest) -> Result<Option<Update>, String> {
    let mut builder = app.updater_builder().version_comparator(|_, _| true);
    if manifest == Manifest::Testing {
        let url = Url::parse(TESTING_MANIFEST).map_err(|e| e.to_string())?;
        builder = builder.endpoints(vec![url]).map_err(|e| e.to_string())?;
    }
    builder.build().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())
}

/// The update this launcher should install on its channel, or `None` when it stays as it is.
///
/// The release manifest is always read; on the testing channel the testing one too. A testing
/// manifest that cannot be read (none published yet, offline) is only logged and the release one
/// decides alone. A release manifest that cannot be read is an `Err`, unless the testing one was
/// read, which then decides alone.
async fn find_update(app: &AppHandle) -> Result<Option<Update>, String> {
    let channel = channel(app);
    let current = app.package_info().version.clone();
    let mut release = None;
    let mut testing = None;
    let mut release_error = None;
    for manifest in channel.manifests() {
        match (manifest, read_manifest(app, *manifest).await) {
            (Manifest::Release, Ok(update)) => release = update,
            (Manifest::Release, Err(error)) => release_error = Some(error),
            (Manifest::Testing, Ok(update)) => testing = update,
            (Manifest::Testing, Err(error)) => log::info!("The testing manifest could not be read: {error}"),
        }
    }
    if let Some(error) = release_error {
        if testing.is_none() {
            return Err(error);
        }
        log::info!("The release manifest could not be read, the testing one decides: {error}");
    }
    let version = |update: &Option<Update>| update.as_ref().and_then(|update| Version::parse(&update.version).ok());
    let (release_version, testing_version) = (version(&release), version(&testing));
    let chosen = update_channel::choose(channel, &current, release_version.as_ref(), testing_version.as_ref());
    log::info!(
        "Update check on the {channel:?} channel: running {current}, release {}, testing {}, chosen {chosen:?}.",
        release_version.as_ref().map_or_else(|| "-".to_owned(), Version::to_string),
        testing_version.as_ref().map_or_else(|| "-".to_owned(), Version::to_string),
    );
    Ok(match chosen {
        Some(Manifest::Release) => release,
        Some(Manifest::Testing) => testing,
        None => None,
    })
}

/// Opens the update window, or brings it back, and hides the main window: to the player, the
/// launcher closes and the update takes its place.
pub fn open_window(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(WINDOW) {
        window.show().map_err(|e| e.to_string())?;
        let _ = window.set_focus();
    } else {
        let (width, height) = WINDOW_SIZE;
        WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App(PAGE.into()))
            .title("Azura")
            .inner_size(width, height)
            .resizable(false)
            .maximizable(false)
            .center()
            .theme(Some(tauri::Theme::Dark))
            .focused(true)
            .build()
            .map_err(|e| e.to_string())?;
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    Ok(())
}

/// Closes the update window and shows the main one again.
fn close_window(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.close();
    }
}

/// Moves the update to `phase` and tells the windows.
fn enter(app: &AppHandle, pending: &mut PendingUpdate, phase: UpdatePhase) {
    pending.phase = phase;
    app.state::<UpdateState>().set(Some(pending.clone()));
    let _ = app.emit(PHASE_EVENT, phase);
}

/// Writes what the new launcher needs to carry on (it prepares the game, then shows itself) and
/// restarts into it.
fn restart_into(app: &AppHandle, pending: &PendingUpdate) -> Result<(), String> {
    let mut carried = pending.clone();
    carried.phase = UpdatePhase::Game;
    let file = pending_file(app)?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&file, serde_json::to_vec(&carried).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    app.restart();
}

/// Downloads and installs the newer version in the update window, then restarts the launcher into
/// it. Only returns when something failed: the update window then closes and the main one is back.
pub async fn install(app: AppHandle) -> Result<(), String> {
    let result = run_install(&app).await;
    if result.is_err() {
        app.state::<UpdateState>().set(None);
        if let Ok(file) = pending_file(&app) {
            let _ = std::fs::remove_file(file);
        }
        close_window(&app);
    }
    result
}

async fn run_install(app: &AppHandle) -> Result<(), String> {
    let current = app.package_info().version.to_string();
    if let Some(version) = simulated_version() {
        return simulate_install(app, current, version).await;
    }
    if cfg!(feature = "dev") {
        return Err("the development launcher does not update itself".to_owned());
    }
    // What the last check found, or, when no check ran yet, what one finds now.
    let update = match app.state::<FoundUpdate>().get() {
        Some(update) => update,
        None => find_update(app).await?.ok_or_else(|| "no update available".to_owned())?,
    };

    let mut pending = PendingUpdate {
        from: current,
        to: update.version.clone(),
        notes: release_notes::list_items(update.body.as_deref().unwrap_or("")),
        phase: UpdatePhase::Download,
    };
    enter(app, &mut pending, UpdatePhase::Download);
    open_window(app)?;

    // The download ends with the signature check, which `download` does before it returns.
    let mut downloaded: u64 = 0;
    let verify_app = app.clone();
    let bytes = update
        .download(
            |chunk, total| {
                downloaded += chunk as u64;
                let _ = app.emit(PROGRESS_EVENT, Progress { downloaded, total });
            },
            move || {
                let _ = verify_app.emit(PHASE_EVENT, UpdatePhase::Verify);
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    enter(app, &mut pending, UpdatePhase::Install);
    update.install(bytes).map_err(|e| e.to_string())?;
    enter(app, &mut pending, UpdatePhase::Restart);
    restart_into(app, &pending)
}

/// Development only: the update window's steps with a pretend download, ending in a restart that
/// carries on as a real update would.
async fn simulate_install(app: &AppHandle, current: String, version: String) -> Result<(), String> {
    let mut pending = PendingUpdate {
        from: current,
        to: version,
        notes: vec![
            "A simulated update: nothing is downloaded or installed.".to_owned(),
            "Each step takes a moment, as a real update would.".to_owned(),
        ],
        phase: UpdatePhase::Download,
    };
    enter(app, &mut pending, UpdatePhase::Download);
    open_window(app)?;
    let total = 40_000_000u64;
    for step in 1..=40u64 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let _ = app.emit(PROGRESS_EVENT, Progress { downloaded: step * total / 40, total: Some(total) });
    }
    for phase in [UpdatePhase::Verify, UpdatePhase::Install, UpdatePhase::Restart] {
        enter(app, &mut pending, phase);
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
    }
    restart_into(app, &pending)
}

/// At start: an update that has just been installed shows its window again at once, at the step of
/// preparing the game. One that did not take (the launcher is still the old version) is forgotten.
pub fn resume(app: &AppHandle) {
    let Ok(file) = pending_file(app) else { return };
    let Ok(text) = std::fs::read(&file) else { return };
    let current = app.package_info().version.to_string();
    let pending = serde_json::from_slice::<PendingUpdate>(&text).ok();
    let took = pending.as_ref().is_some_and(|pending| pending.to == current || simulated_version().is_some());
    if !took {
        let _ = std::fs::remove_file(&file);
        return;
    }
    app.state::<UpdateState>().set(pending);
    if let Err(error) = open_window(app) {
        log::warn!("The update window could not open: {error}");
        finish(app);
    }
}

/// As the launcher starts, unless an update carries on (`resume`): the update window opens saying it
/// looks for a newer version, while the main window (hidden at start, tauri.conf.json) loads behind
/// it. The interface looks and then either installs what it found in this same window or ends the
/// check (`end_check`), which shows the launcher.
pub fn open_check(app: &AppHandle) {
    if app.state::<UpdateState>().get().is_some() {
        return;
    }
    let mut pending = PendingUpdate {
        from: app.package_info().version.to_string(),
        to: String::new(),
        notes: Vec::new(),
        phase: UpdatePhase::Check,
    };
    enter(app, &mut pending, UpdatePhase::Check);
    if let Err(error) = open_window(app) {
        log::warn!("The update window could not open for the start's check: {error}");
        finish(app);
        return;
    }
    // Closing the window while it looks must not leave the launcher running with no window: the
    // check ends and the launcher shows.
    if let Some(window) = app.get_webview_window(WINDOW) {
        let closing = app.clone();
        window.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                end_check(&closing);
            }
        });
    }
    let watched = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CHECK_GIVE_UP).await;
        if end_check(&watched) {
            log::warn!("The start's update check was never ended: showing the launcher anyway.");
        }
    });
}

/// Ends the start's check when it is still on (nothing was found, or the look failed): its window
/// closes and the launcher shows. An update under way, or one carried across a restart, is left
/// alone. Returns whether the check was on.
pub fn end_check(app: &AppHandle) -> bool {
    let checking = app.state::<UpdateState>().get().is_some_and(|pending| pending.phase == UpdatePhase::Check);
    if checking {
        finish(app);
    }
    checking
}

/// Ends an update: forgets it, closes its window and shows the main one. Returns what it was, if
/// there was one, for the interface to say it is installed.
pub fn finish(app: &AppHandle) -> Option<PendingUpdate> {
    let pending = app.state::<UpdateState>().get();
    app.state::<UpdateState>().set(None);
    if let Ok(file) = pending_file(app) {
        let _ = std::fs::remove_file(file);
    }
    close_window(app);
    pending
}

#[cfg(test)]
mod tests {
    use super::{PendingUpdate, UpdatePhase};

    #[test]
    fn the_check_phase_reaches_the_window_as_check() {
        assert_eq!(serde_json::to_string(&UpdatePhase::Check).unwrap(), "\"check\"");
    }

    #[test]
    fn a_pending_update_survives_the_restart_as_json() {
        let pending = PendingUpdate {
            from: "0.6.13".into(),
            to: "0.7.0".into(),
            notes: vec!["Ranked matches.".into()],
            phase: UpdatePhase::Game,
        };
        let text = serde_json::to_string(&pending).unwrap();
        assert!(text.contains("\"phase\":\"game\""));
        let back: PendingUpdate = serde_json::from_str(&text).unwrap();
        assert_eq!((back.from.as_str(), back.to.as_str(), back.phase), ("0.6.13", "0.7.0", UpdatePhase::Game));
    }

    #[test]
    fn a_pending_update_carries_test_versions_both_ways() {
        // Up to a test build, and back down from one to the release (the one downgrade).
        for (from, to) in [("0.7.4", "0.7.5-test.1"), ("0.7.5-test.3", "0.7.4")] {
            let pending = PendingUpdate { from: from.into(), to: to.into(), notes: Vec::new(), phase: UpdatePhase::Game };
            let back: PendingUpdate = serde_json::from_str(&serde_json::to_string(&pending).unwrap()).unwrap();
            assert_eq!((back.from.as_str(), back.to.as_str()), (from, to));
            // `resume` compares `to` with the running version as Tauri prints it, which is how the
            // updater prints the manifest's version too.
            assert_eq!(semver::Version::parse(to).unwrap().to_string(), to);
        }
    }
}
