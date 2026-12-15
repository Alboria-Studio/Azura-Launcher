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
//! - At start this module owns the whole update, so the launcher never shows before it is current:
//!   the update window looks for a newer version ([`open_check`]) while the main window loads
//!   hidden, and installs what it finds in that same window. The main window shows only when there
//!   is nothing to install (none published, offline, no answer within [`START_CHECK`]) or the
//!   install failed. The outcome reaches the interface as [`StartCheckOutcome`].
//! - While the launcher is open, the interface looks every few minutes and when the window comes
//!   to the front, and asks the player; it starts the install once the game is closed.
//! - Installing closes the main window; a small window of its own (`update.html`, 560 × 400, not
//!   resizable) shows the steps: download, signature, install, restart and, in the new launcher,
//!   preparing the game from the new player kit. A file in the app's data folder
//!   (`update-pending.json`) carries the update across the restart; the new launcher opens the
//!   update window again at once, prepares the runtime from the new kit itself ([`resume`]) and
//!   only then shows the main window, telling the interface with [`UpdateDone`].
//!
//! The game runtime is not downloaded: it is built on the player's machine from their own copy of
//! the game. A new launcher brings a new player kit, and the builder then rebuilds or relinks the
//! runtime from it (`builder.rs`).

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
/// How long the start's check waits for the update manifests before the launcher shows without
/// them. An answer that comes later still reaches the interface, which then asks the player.
const START_CHECK: Duration = Duration::from_secs(15);
/// How long the start's check window shows at least, so it never just flashes.
const START_CHECK_MIN: Duration = Duration::from_millis(700);
/// A last safety net: if the start's check never ends (its task died), the launcher shows anyway.
const CHECK_GIVE_UP: Duration = Duration::from_secs(45);
/// Event carrying the start check's outcome ([`StartCheckOutcome`]) to the main window.
pub const START_CHECK_EVENT: &str = "update-start-check";
/// Event carrying the end of an update ([`UpdateDone`]) to the main window, after the restart.
pub const DONE_EVENT: &str = "update-done";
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

/// What the start's check came to, for the interface: it reads it with `start_check_outcome` or
/// hears it as [`START_CHECK_EVENT`], whichever comes first (the main window may load after it).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StartCheckOutcome {
    /// No newer version, or none could be read (offline, the host did not answer in time).
    Nothing,
    /// A newer version answered after the launcher had shown (late, or the player closed the
    /// check's window): the interface asks, as for one found while it is open.
    Found { update: UpdateInfo },
    /// A newer version was found and its install failed: the launcher shows, playing without
    /// online, and offers it again.
    Failed { update: UpdateInfo, error: String },
}

/// The start check's outcome, once it has one.
#[derive(Default)]
pub struct StartCheck(Mutex<Option<StartCheckOutcome>>);

impl StartCheck {
    pub fn get(&self) -> Option<StartCheckOutcome> {
        self.0.lock().ok().and_then(|outcome| outcome.clone())
    }

    fn set(&self, value: StartCheckOutcome) {
        if let Ok(mut outcome) = self.0.lock() {
            *outcome = Some(value);
        }
    }
}

/// An update that ended in this launcher (after its restart): the versions, and why preparing the
/// game failed if it did (a `BuildError` as the interface reads it), for the toast and Play.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDone {
    pub from: String,
    pub to: String,
    pub build_error: Option<serde_json::Value>,
}

/// The update that ended in this launcher, once it has.
#[derive(Default)]
pub struct UpdateDoneState(Mutex<Option<UpdateDone>>);

impl UpdateDoneState {
    pub fn get(&self) -> Option<UpdateDone> {
        self.0.lock().ok().and_then(|done| done.clone())
    }

    fn set(&self, value: UpdateDone) {
        if let Ok(mut done) = self.0.lock() {
            *done = Some(value);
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
        let installing = app.state::<UpdateState>().get().is_some_and(|pending| pending.phase != UpdatePhase::Check);
        if installing || pending_file(app).is_ok_and(|file| file.exists()) {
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
    if handover_holds_updates(app) {
        log::info!("No update check: the hand-over to the Alboria app is under way or done.");
        return Ok(None);
    }
    let update = find_update(app).await?;
    app.state::<FoundUpdate>().set(update.clone());
    Ok(update.map(|update| UpdateInfo::new(update.version.clone(), update.current_version.clone(), update.body.clone())))
}

/// Whether the hand-over to the Alboria app holds the launcher's own updates (macOS only): while it
/// runs, an update would restart the launcher in the middle of it, and once it is done the app
/// updates the game and the launcher never updates again. Off macOS there is no hand-over and this
/// is always false.
fn handover_holds_updates(app: &AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    return crate::handover::holds_updates(app);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        false
    }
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
    if handover_holds_updates(app) {
        return Err("no update while the hand-over to the Alboria app is under way or done".to_owned());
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
/// preparing the game, and prepares it here (`prepare_runtime_after_update` in lib.rs: the runtime
/// rebuilt or relinked from the new kit when it needs it). Only then does the main window show,
/// told how it went by [`DONE_EVENT`]. One that did not take (the launcher is still the old
/// version) is forgotten.
pub fn resume(app: &AppHandle) {
    let Ok(file) = pending_file(app) else { return };
    let Ok(text) = std::fs::read(&file) else { return };
    let current = app.package_info().version.to_string();
    let pending = serde_json::from_slice::<PendingUpdate>(&text).ok();
    let took = pending.as_ref().is_some_and(|pending| pending.to == current || simulated_version().is_some());
    if !took {
        log::warn!(
            "An update to {} did not take (this launcher is {current}): forgotten.",
            pending.as_ref().map_or("?", |pending| pending.to.as_str())
        );
        let _ = std::fs::remove_file(&file);
        return;
    }
    log::info!("Update to {current} installed: preparing the game before the launcher shows.");
    app.state::<UpdateState>().set(pending);
    if let Err(error) = open_window(app) {
        log::warn!("The update window could not open: {error}");
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        let build_error = match crate::prepare_runtime_after_update(&app).await {
            Ok(true) => {
                log::info!("The runtime was prepared from the new kit.");
                None
            }
            Ok(false) => {
                log::info!("The runtime needed nothing from the new kit.");
                None
            }
            Err(error) => {
                log::warn!("Preparing the runtime from the new kit failed: {error:?}");
                serde_json::to_value(&error).ok()
            }
        };
        tokio::time::sleep(START_CHECK_MIN.saturating_sub(started.elapsed())).await;
        wait_for_main_window(&app).await;
        let ended = finish(&app);
        let done = UpdateDone {
            from: ended.as_ref().map(|pending| pending.from.clone()).unwrap_or_default(),
            to: ended.map(|pending| pending.to).unwrap_or_default(),
            build_error,
        };
        app.state::<UpdateDoneState>().set(done.clone());
        let _ = app.emit(DONE_EVENT, done);
    });
}

/// As the launcher starts, unless an update carries on (`resume`): the update window opens saying it
/// looks for a newer version, while the main window (hidden at start, tauri.conf.json) loads behind
/// it. The look happens here, without waiting for the interface ([`run_start_check`]): what it finds
/// installs in this same window, so the launcher never shows before it is current.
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
    let checking = app.clone();
    tauri::async_runtime::spawn(async move { run_start_check(&checking).await });
    let watched = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CHECK_GIVE_UP).await;
        if end_check(&watched) {
            log::warn!("The start's update check was never ended: showing the launcher anyway.");
        }
    });
}

/// The start's look for a newer version. Found while the check's window still stands, it installs
/// at once (the main window stays hidden, and the launcher restarts into the new version). Nothing
/// found, or no answer within [`START_CHECK`], ends the check and shows the launcher; an answer
/// that comes later is still given to the interface ([`StartCheckOutcome::Found`]), which asks.
async fn run_start_check(app: &AppHandle) {
    let started = Instant::now();
    let look = check(app);
    tokio::pin!(look);
    let answer = match tokio::time::timeout(START_CHECK, &mut look).await {
        Ok(answer) => answer,
        Err(_) => {
            log::warn!("The start's update check had no answer in {} s: showing the launcher.", START_CHECK.as_secs());
            wait_for_main_window(app).await;
            end_check(app);
            look.await
        }
    };
    let update = match answer {
        Ok(update) => update,
        Err(error) => {
            log::info!("The start's update check could not read the manifests: {error}");
            None
        }
    };
    let Some(update) = update else {
        log::info!("The start's update check found nothing newer.");
        tokio::time::sleep(START_CHECK_MIN.saturating_sub(started.elapsed())).await;
        wait_for_main_window(app).await;
        end_check(app);
        tell_start_outcome(app, StartCheckOutcome::Nothing);
        return;
    };
    // The check's window may be gone: no answer in time, or the player closed it.
    let still_checking = app.state::<UpdateState>().get().is_some_and(|pending| pending.phase == UpdatePhase::Check);
    if !still_checking {
        log::info!("Update {} found after the launcher showed: the interface asks.", update.version);
        tell_start_outcome(app, StartCheckOutcome::Found { update });
        return;
    }
    log::info!("Update {} found at start: installing it before the launcher shows.", update.version);
    // `install` only returns on a failure, having shown the launcher again.
    if let Err(error) = install(app.clone()).await {
        log::warn!("Installing update {} at start failed: {error}", update.version);
        tell_start_outcome(app, StartCheckOutcome::Failed { update, error });
    }
}

/// Waits until the main window exists (it is created hidden as the app starts, maybe after this
/// module's work began), so closing the update window can show it; ten seconds at most.
async fn wait_for_main_window(app: &AppHandle) {
    for _ in 0..200 {
        if app.get_webview_window("main").is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    log::warn!("The main window did not appear in 10 s.");
}

/// Keeps the start check's outcome for the interface and tells it.
fn tell_start_outcome(app: &AppHandle, outcome: StartCheckOutcome) {
    app.state::<StartCheck>().set(outcome.clone());
    let _ = app.emit(START_CHECK_EVENT, outcome);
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
