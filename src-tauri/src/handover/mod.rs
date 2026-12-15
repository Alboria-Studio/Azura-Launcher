//! The hand-over to the Alboria app, macOS only (alboria-notes: `alboria-app/azura-handover.md`).
//!
//! Azura 1.0 is the last Azura release, so everything the launcher needs for the hand-over ships in
//! it, dormant: nothing happens until our server publishes a signed signal ([`signal`]) that opens
//! it. Until then the only thing this module does is read that signal at start, after the
//! launcher's own update check, and once a day while open; an absent one (today's 404) means no
//! screen, no file written and nothing sent.
//!
//! The launcher takes part in step 1 only. It downloads and checks the app ([`install`]), installs
//! it into Applications, writes the export ([`export`]), starts the app with `--import-from-azura`
//! and waits up to 10 minutes for its result file ([`result`]). On `done` it records
//! `handover_app_done`, moves its own `.app` to the Trash and quits: from then on Gears 3 is played
//! from the Alboria app, from the launcher's data folder, which stays where it is. A launcher
//! started again after that (from the Trash, or because the move failed) opens the app and quits
//! ([`after_handover`]). Step 2, the move to Sera Collection, is the app's.
//!
//! While the step runs or is waited for, and ever after it is done, the launcher neither checks for
//! nor installs an update of itself, and Play is held while it runs.
//!
//! The development launcher reads a signal of its own from its data folder
//! (`handover/signal/handover.json` and its `.sig`), signed with a development key compiled into
//! development builds only, and hands over to the development app, signed ad hoc. None of that is
//! compiled into the published launcher.
//!
//! Any failure leaves the launcher as it was, says what failed and offers the diagnostic file; the
//! hand-over is offered again at the next start.
//!
//! The interface follows one value, [`View`], read with `handover_check` and heard as
//! [`VIEW_EVENT`]; `src/handover.js` draws it.

mod export;
mod install;
mod result;
mod signal;
mod time;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::alboria::Alboria;
use crate::game_folder::{self, FolderCheck};
use crate::versions::Registry;

/// The signal the published launcher reads.
#[cfg(not(feature = "dev"))]
const SIGNAL_URL: &str = "https://updates.alboria.org/launcher-updates/handover.json";
/// The development launcher's signal, in its data folder, never fetched from the download host.
#[cfg(feature = "dev")]
const DEV_SIGNAL_FILE: &str = "handover/signal/handover.json";
/// The public half of the development key that signs that signal (updater base64 format). The
/// published launcher has no such key: a signal signed with it opens nothing for players.
#[cfg(feature = "dev")]
const DEV_SIGNAL_KEY: &str = include_str!("../../keys/handover-dev.pub");
/// Whether this is the development launcher, whose signal, installer and app are local.
const DEV: bool = cfg!(feature = "dev");
/// How long reading the signal may take before it counts as absent.
#[cfg(not(feature = "dev"))]
const SIGNAL_TIMEOUT: Duration = Duration::from_secs(15);
/// While the launcher is open, the signal is read again at most this often.
const RECHECK: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the launcher reads the result file while it waits.
const POLL: Duration = Duration::from_secs(1);
/// How long the hand-over waits for the start's sign-in before it counts as offline.
const SESSION_WAIT: Duration = Duration::from_secs(30);
/// How long the "done" screen shows before the launcher moves itself to the Trash and quits.
const DONE_PAUSE: Duration = Duration::from_secs(5);
/// Event carrying the [`View`] to the interface each time it changes.
pub const VIEW_EVENT: &str = "handover";

/// The hand-over's folder in the launcher's data folder, and what it holds.
const FOLDER: &str = "handover";
const EXPORT_FILE: &str = "handover.json";
const RESULT_FILE: &str = "result.json";
const DOWNLOAD_FILE: &str = "download/Alboria App.zip";
const STAGING_DIR: &str = "staging";
const ASIDE_DIR: &str = "replaced";

/// A failure, with a stable code shared with the app (contract section 7) and a message for the
/// log and the diagnostic file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
}

impl Failure {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.to_owned(), message: message.into() }
    }
}

/// The launcher's part of the hand-over as its progress screen names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Checking this Mac and an app that may already be installed.
    Check,
    Download,
    /// Checking the download and the app's signature.
    Verify,
    Install,
    /// Writing the export and starting the app.
    Open,
}

/// What the interface shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum View {
    /// Nothing: no signal, or the hand-over is not open for this launcher.
    None,
    /// The explanation, with Install and, before its date (`automatic_from`, `YYYY-MM-DD`), Later.
    #[serde(rename_all = "camelCase")]
    Offer { automatic: bool, automatic_from: Option<String> },
    /// The launcher's own part, with the download's progress.
    #[serde(rename_all = "camelCase")]
    Working { phase: Phase, downloaded: u64, total: u64 },
    /// The app has it: the launcher waits for its result.
    Waiting,
    /// The app reported it done: the launcher moves itself to the Trash and quits.
    Done,
    /// It failed or was cancelled: what to say, by code.
    #[serde(rename_all = "camelCase")]
    Failed { code: String, message: String },
}

/// The hand-over's state in the running launcher.
#[derive(Default)]
pub struct Handover {
    view: Mutex<Option<View>>,
    signal: Mutex<Option<signal::Signal>>,
    checked_at: Mutex<Option<Instant>>,
    started: AtomicBool,
}

impl Handover {
    fn view(&self) -> View {
        self.view.lock().ok().and_then(|view| view.clone()).unwrap_or(View::None)
    }

    /// The hand-over runs, is waited for, or is done and the launcher is about to quit.
    fn busy(&self) -> bool {
        matches!(self.view(), View::Working { .. } | View::Waiting | View::Done)
    }
}

/// Sets the view without telling the interface, for a command that returns it.
fn keep(app: &AppHandle, view: View) {
    if let Ok(mut current) = app.state::<Handover>().view.lock() {
        *current = Some(view);
    }
}

/// Sets the view and tells the interface.
fn show(app: &AppHandle, view: View) {
    if let Ok(mut current) = app.state::<Handover>().view.lock() {
        if current.as_ref() == Some(&view) {
            return;
        }
        *current = Some(view.clone());
    }
    let _ = app.emit(VIEW_EVENT, view);
}

fn folder(app: &AppHandle) -> Result<PathBuf, Failure> {
    Ok(data_folder(app)?.join(FOLDER))
}

fn data_folder(app: &AppHandle) -> Result<PathBuf, Failure> {
    app.path().app_data_dir().map_err(|e| Failure::new("export_invalid", e.to_string()))
}

fn result_path(app: &AppHandle) -> Option<PathBuf> {
    folder(app).ok().map(|folder| folder.join(RESULT_FILE))
}

fn read_result(path: &Path) -> Option<result::ResultFile> {
    result::parse(&std::fs::read(path).ok()?)
}

fn remove_result(app: &AppHandle) {
    if let Some(path) = result_path(app) {
        let _ = std::fs::remove_file(path);
    }
}

/// Whether the app has reported the hand-over done, now or at an earlier start.
fn handed_over(app: &AppHandle) -> bool {
    crate::settings_paths(app).and_then(|paths| paths.handover_app_done()).unwrap_or(false)
}

fn record_done(app: &AppHandle) {
    if let Err(error) = crate::settings_paths(app).and_then(|paths| paths.record_handover_app_done()) {
        log::warn!("Recording the hand-over done failed: {error}");
    }
}

// --- The signal's source --------------------------------------------------------------------------

/// The keys a signal may be signed with: the published launcher's updater key, from
/// `tauri.conf.json`, or for the development launcher its development key only, so test content is
/// never signed with the release key.
fn signal_keys(app: &AppHandle) -> Vec<String> {
    #[cfg(feature = "dev")]
    {
        let _ = app;
        let key = DEV_SIGNAL_KEY.trim();
        (!key.is_empty()).then(|| key.to_owned()).into_iter().collect()
    }
    #[cfg(not(feature = "dev"))]
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .into_iter()
        .collect()
}

/// The code signatures the app may carry: Alboria's Developer ID with the signal's Team ID, or for
/// the development launcher any valid one (its app is signed ad hoc).
fn signature_policy(signal: &signal::Signal) -> Result<install::SignaturePolicy, Failure> {
    #[cfg(feature = "dev")]
    {
        let _ = signal;
        Ok(install::SignaturePolicy::AdHoc)
    }
    #[cfg(not(feature = "dev"))]
    signal
        .team_id()
        .map(|team_id| install::SignaturePolicy::Alboria { team_id: team_id.to_owned() })
        .ok_or_else(|| Failure::new("signal_invalid", "the signal names no Team ID"))
}

// --- Reading the signal ----------------------------------------------------------------------

/// Downloads `url` as bytes, or `None` for any failure (offline, 404, too slow).
#[cfg(not(feature = "dev"))]
async fn fetch(client: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        log::info!("The hand-over signal {url} answered {}.", response.status());
        return None;
    }
    response.bytes().await.ok().map(|bytes| bytes.to_vec())
}

/// The signal's bytes and its signature's text, or `None` when either is missing.
#[cfg(not(feature = "dev"))]
async fn signal_files(_app: &AppHandle) -> Option<(Vec<u8>, String)> {
    let client = install::http_client()
        .timeout(SIGNAL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let data = fetch(&client, SIGNAL_URL).await?;
    let Some(signature) = fetch(&client, &format!("{SIGNAL_URL}.sig")).await else {
        log::warn!("The hand-over signal has no signature: ignored.");
        return None;
    };
    Some((data, String::from_utf8_lossy(&signature).into_owned()))
}

/// The development launcher's signal, from its data folder.
#[cfg(feature = "dev")]
async fn signal_files(app: &AppHandle) -> Option<(Vec<u8>, String)> {
    let path = data_folder(app).ok()?.join(DEV_SIGNAL_FILE);
    let data = std::fs::read(&path).ok()?;
    let Ok(signature) = std::fs::read_to_string(path.with_extension("json.sig")) else {
        log::warn!("The development hand-over signal has no signature: ignored.");
        return None;
    };
    Some((data, signature))
}

async fn read_signal(app: &AppHandle) -> Option<signal::Signal> {
    let (data, signature) = signal_files(app).await?;
    if !signal::verify(&data, &signature, &signal_keys(app)) {
        log::warn!("The hand-over signal's signature is not valid: ignored.");
        return None;
    }
    let parsed = signal::parse(&data, DEV);
    if parsed.is_none() {
        log::warn!("The hand-over signal is not one this launcher reads: ignored.");
    }
    parsed
}

// --- At start ----------------------------------------------------------------------------------

/// A result file found when the interface first asks, before the signal: one left from an earlier
/// attempt that did not end in `done` (a `done` is handled before the window opens,
/// [`after_handover`]) is logged and removed, so the hand-over is offered again.
fn clear_old_result(app: &AppHandle) {
    let Some(path) = result_path(app) else { return };
    if let result::AtStart::Ended(outcome) = result::at_start(read_result(&path).as_ref()) {
        log::info!("A hand-over result from an earlier start: {outcome:?}; offered again.");
        let _ = std::fs::remove_file(&path);
    }
}

/// Whether the signal is read now: at the first call, then at most once a day.
fn due(state: &Handover) -> bool {
    let Ok(mut checked) = state.checked_at.lock() else { return false };
    if checked.is_some_and(|at| at.elapsed() < RECHECK) {
        return false;
    }
    *checked = Some(Instant::now());
    true
}

/// What the interface shows now, after reading the signal when it is due. The interface calls it
/// once its start's update check has ended, and again from time to time while open.
#[tauri::command]
pub async fn handover_check(app: AppHandle) -> View {
    let state = app.state::<Handover>();
    if state.busy() {
        return state.view();
    }
    if !state.started.swap(true, Ordering::SeqCst) {
        clear_old_result(&app);
    }
    if !due(&state) {
        return state.view();
    }
    let Some(signal) = read_signal(&app).await else {
        *state.signal.lock().unwrap() = None;
        keep(&app, View::None);
        return View::None;
    };
    let done = handed_over(&app);
    let offer = signal::decide(&signal, done, time::today(time::now_seconds()), DEV);
    log::info!("Hand-over signal read: {offer:?} (done before: {done}).");
    let view = offer.map_or(View::None, |offer| View::Offer {
        automatic: offer.automatic,
        automatic_from: signal.app.as_ref().and_then(|app| app.automatic_from.clone()).filter(|date| time::parse_date(date).is_some()),
    });
    *state.signal.lock().unwrap() = Some(signal);
    // Returned, not also sent as an event: an event that arrived after the answer would show the
    // offer again over the hand-over it started.
    keep(&app, view.clone());
    view
}

/// The view as it is, for a page that loads after it changed.
#[tauri::command]
pub fn handover_view(state: tauri::State<'_, Handover>) -> View {
    state.view()
}

/// The player closed an offer (Later) or a failure: nothing shows until the next start.
#[tauri::command]
pub fn handover_dismiss(state: tauri::State<'_, Handover>) {
    if !state.busy()
        && let Ok(mut view) = state.view.lock()
    {
        *view = Some(View::None);
    }
}

/// Starts the hand-over: the launcher's part runs in the background, telling the interface its
/// [`View`]s. Refused while it runs, without a signal that opens it, and while the game runs (the
/// launcher quits at the end).
#[tauri::command]
pub fn handover_start(app: AppHandle, process: tauri::State<'_, crate::runtime::GameProcess>) -> Result<(), Failure> {
    let state = app.state::<Handover>();
    if state.busy() {
        return Err(Failure::new("busy", "the hand-over is already under way"));
    }
    if !matches!(state.view(), View::Offer { .. } | View::Failed { .. }) {
        return Err(Failure::new("signal_invalid", "no signal opens the hand-over"));
    }
    if process.is_running() {
        return Err(Failure::new("game_running", "the game is running"));
    }
    show(&app, View::Working { phase: Phase::Check, downloaded: 0, total: 0 });
    let running = app.clone();
    tauri::async_runtime::spawn(async move {
        match run(&running).await {
            Ok(()) => wait(&running).await,
            Err(failure) => fail(&running, failure),
        }
    });
    Ok(())
}

/// Shows `failure` and cleans up what this attempt made. A partial download is kept when the
/// download itself failed, so the next start resumes it.
fn fail(app: &AppHandle, failure: Failure) {
    log::warn!("The hand-over failed: {} ({}).", failure.code, failure.message);
    clean_up(app, failure.code == "download_failed");
    show(app, View::Failed { code: failure.code, message: failure.message });
}

/// Removes the staging folder, what was moved aside, and the download unless `keep_download`.
fn clean_up(app: &AppHandle, keep_download: bool) {
    let Ok(folder) = folder(app) else { return };
    let _ = std::fs::remove_dir_all(folder.join(STAGING_DIR));
    let _ = std::fs::remove_dir_all(folder.join(ASIDE_DIR));
    if !keep_download {
        let _ = std::fs::remove_dir_all(folder.join(DOWNLOAD_FILE).parent().expect("the download's folder"));
    }
}

/// Whether the Alboria service has answered a session request in this run. A hand-over started
/// right after the launcher opens gives the start's sign-in a moment to come back.
async fn session_answered(app: &AppHandle) -> bool {
    let started = Instant::now();
    while app.state::<Alboria>().session().is_none() {
        if started.elapsed() >= SESSION_WAIT {
            return false;
        }
        tokio::time::sleep(POLL).await;
    }
    true
}

// --- The launcher's part ------------------------------------------------------------------------

/// The app to start: one already installed that is recent enough and passes the signature checks,
/// or the signal's installer, downloaded, checked and installed.
async fn ready_app(app: &AppHandle, installer: &signal::Installer, policy: install::SignaturePolicy) -> Result<PathBuf, Failure> {
    let identity = install::TARGET_APP;
    let folders = install::application_folders();
    if let Some(existing) = install::installed(&folders, identity) {
        let version = install::bundle_info(&existing).map(|(_, version)| version).unwrap_or_default();
        let recent = install::app_version_at_least(&version, &installer.version);
        match install::check_signature(&existing, identity, &policy) {
            Ok(()) if recent => {
                log::info!("Using the Alboria app already installed at {} ({version}).", existing.display());
                return Ok(existing);
            }
            Ok(()) => log::info!("The installed Alboria app is {version}, older than the signal's: replacing it."),
            Err(failure) => log::warn!("The installed Alboria app does not pass its checks ({}): replacing it.", failure.message),
        }
    }
    let folder = folder(app)?;
    let zip = folder.join(DOWNLOAD_FILE);
    show(app, View::Working { phase: Phase::Download, downloaded: 0, total: installer.size });
    let progress_app = app.clone();
    let mut last = Instant::now() - Duration::from_secs(1);
    install::download(&installer.url, &zip, installer.size, DEV, |downloaded, total| {
        // A few updates a second are enough for the bar.
        if last.elapsed() >= Duration::from_millis(200) || downloaded == total {
            last = Instant::now();
            show(&progress_app, View::Working { phase: Phase::Download, downloaded, total });
        }
    })
    .await?;
    show(app, View::Working { phase: Phase::Verify, downloaded: installer.size, total: installer.size });
    let staging = folder.join(STAGING_DIR);
    let (size, sha256) = (installer.size, installer.sha256.clone());
    let staged = blocking(move || {
        install::check_installer(&zip, size, &sha256).inspect_err(|_| {
            let _ = std::fs::remove_file(&zip);
        })?;
        let staged = install::unpack(&zip, &staging, identity)?;
        install::check_signature(&staged, identity, &policy)?;
        Ok(staged)
    })
    .await?;
    show(app, View::Working { phase: Phase::Install, downloaded: installer.size, total: installer.size });
    let aside = folder.join(ASIDE_DIR);
    blocking(move || install::install(&staged, &folders, &aside, identity)).await
}

/// Runs `work` off the async runtime's threads.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, Failure> + Send + 'static) -> Result<T, Failure> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| Failure::new("install_failed", e.to_string()))?
}

/// The launcher's part, up to the app started with the export.
async fn run(app: &AppHandle) -> Result<(), Failure> {
    let signal = app.state::<Handover>().signal.lock().unwrap().clone();
    let signal = signal.ok_or_else(|| Failure::new("signal_invalid", "the signal is no longer there"))?;
    let policy = signature_policy(&signal)?;
    let app_step = signal.app.as_ref().ok_or_else(|| Failure::new("signal_invalid", "the signal no longer opens the hand-over"))?;
    let installer = app_step
        .installer
        .as_ref()
        .filter(|installer| signal::installer_usable(installer, DEV))
        .ok_or_else(|| Failure::new("signal_invalid", "the signal names no usable installer"))?;
    // The export is written only after a session answer of this run, so a signed-in launcher
    // always names its account and the hand-over never starts offline.
    let settings = crate::settings_paths(app).and_then(|paths| paths.load()).map_err(|e| Failure::new("export_invalid", e))?;
    if settings.account.as_deref() == Some("alboria") && !session_answered(app).await {
        return Err(Failure::new("offline", "the launcher has not reached the Alboria service since it started"));
    }
    if let Some(minimum) = app_step.min_macos.as_deref() {
        let version = install::macos_version().unwrap_or_default();
        if !install::version_at_least(&version, minimum) {
            return Err(Failure::new("macos_too_old", format!("macOS {version}; the Alboria app needs {minimum}")));
        }
    }
    let alboria_app = ready_app(app, installer, policy).await?;

    show(app, View::Working { phase: Phase::Open, downloaded: 0, total: 0 });
    let export_path = folder(app)?.join(EXPORT_FILE);
    let sources = export_sources(app)?;
    let written = export_path.clone();
    blocking(move || export::write(&written, &export::build(&sources)).map_err(|e| Failure::new("export_invalid", e.to_string())))
        .await?;
    remove_result(app);
    install::open_app(&alboria_app, Some(&export_path))?;
    log::info!("The Alboria app was started with the export.");
    clean_up(app, false);
    Ok(())
}

/// What the export is made from, from the launcher's settings and state.
fn export_sources(app: &AppHandle) -> Result<export::Sources, Failure> {
    let invalid = |message: String| Failure::new("export_invalid", message);
    let paths = crate::settings_paths(app).map_err(invalid)?;
    let settings = paths.load().map_err(invalid)?;
    let saves_folder = paths.saves_folder().map_err(invalid)?;
    let session = app.state::<Alboria>().session().map(|session| export::SessionInfo {
        account_id: session.account_id,
        gamertag: session.gamertag,
        tag: session.tag,
    });
    let game = settings.game_folder.as_deref().and_then(|folder| {
        let registry = Registry::bundled();
        match game_folder::check_folder(Path::new(folder), &registry) {
            FolderCheck::Ok { version_id, media_id, .. } => registry
                .versions
                .into_iter()
                .find(|version| version.id == version_id)
                .map(|version| export::GameCopy { xex_sha256: version.xex_sha256, media_id: Some(media_id) }),
            _ => None,
        }
    });
    Ok(export::Sources {
        written_at: time::format_time(time::now_seconds()),
        launcher_version: app.package_info().version.to_string(),
        bundle_id: app.config().identifier.clone(),
        app_path: own_bundle(),
        data_folder: data_folder(app)?,
        installation_key: crate::alboria::installation_key(&saves_folder),
        settings,
        saves_folder,
        session,
        game,
    })
}

// --- Waiting for the app ---------------------------------------------------------------------------

async fn wait(app: &AppHandle) {
    let Some(path) = result_path(app) else { return };
    let started = Instant::now();
    loop {
        let waited = started.elapsed().as_secs() as i64;
        match result::evaluate(read_result(&path).as_ref(), waited) {
            result::Outcome::Waiting => show(app, View::Waiting),
            result::Outcome::Done => {
                log::info!("The Alboria app reported the hand-over done.");
                record_done(app);
                let _ = std::fs::remove_file(&path);
                show(app, View::Done);
                tokio::time::sleep(DONE_PAUSE).await;
                return finish(app.clone());
            }
            result::Outcome::Failed { error } => {
                let _ = std::fs::remove_file(&path);
                let code = if error.code.is_empty() { "other".to_owned() } else { error.code };
                return fail(app, Failure { code, message: error.message });
            }
            result::Outcome::Cancelled => {
                let _ = std::fs::remove_file(&path);
                return fail(app, Failure::new("cancelled", "the Alboria app was closed before it finished"));
            }
            // The file is left in place: a late `done` is still accepted at the next start.
            result::Outcome::Timeout => return fail(app, Failure::new("timeout", format!("no result after {waited} seconds"))),
        }
        tokio::time::sleep(POLL).await;
    }
}

// --- After the hand-over ------------------------------------------------------------------------

/// At start, before the launcher's own update check: when the app has reported the hand-over done
/// (recorded earlier, or a `done` result written after the launcher stopped waiting), the launcher
/// opens the Alboria app, moves itself to the Trash if it is not there yet, and quits. Returns true
/// when it is quitting. With the app no longer installed, it carries on as a launcher that never
/// updates itself.
pub fn after_handover(app: &AppHandle) -> bool {
    if let Some(path) = result_path(app)
        && let result::AtStart::Done = result::at_start(read_result(&path).as_ref())
    {
        log::info!("The Alboria app reported the hand-over done after the launcher stopped waiting.");
        record_done(app);
        let _ = std::fs::remove_file(&path);
    }
    if !handed_over(app) {
        return false;
    }
    let Some(alboria_app) = install::installed(&install::application_folders(), install::TARGET_APP) else {
        log::warn!("The hand-over is done but the Alboria app is not installed: the launcher stays open.");
        return false;
    };
    if let Err(failure) = install::open_app(&alboria_app, None) {
        log::warn!("The Alboria app could not be opened ({}): the launcher stays open.", failure.message);
        return false;
    }
    log::info!("The hand-over is done: the Alboria app is opened in the launcher's place.");
    finish(app.clone());
    true
}

/// The launcher's own `.app`, when it runs from one (not from `cargo run`).
fn own_bundle() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let bundle = executable.ancestors().nth(3)?;
    bundle.extension().is_some_and(|extension| extension == "app").then(|| bundle.to_path_buf())
}

/// Whether `path` is already in the player's Trash.
fn in_trash(path: &Path) -> bool {
    std::env::var_os("HOME").is_some_and(|home| path.starts_with(Path::new(&home).join(".Trash")))
}

/// Moves `path` to the Trash, as the Finder would, so the player can still put it back.
fn move_to_trash(path: &Path) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None).map_err(|error| error.to_string())
}

/// The hand-over is done: the launcher moves its own app to the Trash and quits (section 5). Its
/// data folder, which the Alboria app plays from, is never touched.
fn finish(app: AppHandle) {
    match own_bundle() {
        Some(bundle) if in_trash(&bundle) => log::info!("{} is already in the Trash.", bundle.display()),
        Some(bundle) => match move_to_trash(&bundle) {
            Ok(()) => log::info!("{} is in the Trash: the hand-over is complete.", bundle.display()),
            Err(error) => log::warn!("{} could not be moved to the Trash: {error}", bundle.display()),
        },
        None => log::warn!("The launcher does not run from an app bundle: nothing to move to the Trash."),
    }
    app.exit(0);
}

// --- What the hand-over holds ------------------------------------------------------------------------

/// Whether the launcher's own updates are held: the hand-over runs or is waited for, or it is done
/// (the Alboria app updates the game from then on, and the launcher never updates again).
pub fn holds_updates(app: &AppHandle) -> bool {
    app.state::<Handover>().busy() || handed_over(app)
}

/// Whether Play is held: the hand-over runs or is waited for, and the launcher quits at its end.
pub fn holds_play(app: &AppHandle) -> bool {
    app.state::<Handover>().busy()
}
