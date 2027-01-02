//! Azura launcher: the native side of the Tauri app.
//!
//! The interface lives in `src/` as plain HTML, CSS and JavaScript. This crate opens the
//! window that shows it and exposes the commands the interface calls through `invoke`.

mod account_save;
mod achievements;
mod alboria;
mod builder;
mod diagnostics;
mod disc_image;
mod dev_versions;
mod dlc;
mod game_folder;
mod gamepad;
mod gpus;
mod host_env;
mod install;
mod legal_texts;
mod level_images;
mod prepare;
mod progress;
mod release_notes;
#[cfg(test)]
mod test_support;
mod runtime;
mod save_accounts;
mod save_backups;
mod save_files;
mod saves;
mod sends_left;
mod settings;
mod system;
mod toolchain;
mod update_channel;
mod updater;
mod versions;
mod wave_records;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use achievements::AchievementsState;
use alboria::{Alboria, AlboriaError, CodeSent, Identity, Session};
use game_folder::FolderCheck;
use install::RuntimeStatus;
use runtime::{GameProcess, LaunchError, LaunchFolders};
use save_accounts::Standing;
use save_backups::{BackupInfo, Place};
use saves::{SaveStatus, SavesError, Whose};
use settings::{Settings, SettingsPaths};
use system::SystemInfo;
use toolchain::CompilerStatus;
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use updater::UpdateInfo;
use versions::Registry;

/// Opens the native folder picker and checks the chosen folder.
///
/// Returns `None` when the user cancels. It is `async` so Tauri runs it off the main thread: the
/// blocking picker would otherwise freeze the window it belongs to.
#[tauri::command]
async fn pick_game_folder(app: tauri::AppHandle) -> Option<FolderCheck> {
    let picked = app.dialog().file().blocking_pick_folder()?;
    let path = picked.into_path().ok()?;
    Some(game_folder::check_folder(&path, &Registry::bundled()))
}

/// Opens the native file picker for a disc image (`.iso`) of the game and checks it. Returns
/// `None` when the user cancels. `async` for the same reason as `pick_game_folder`.
#[tauri::command]
async fn pick_game_image(app: tauri::AppHandle) -> Option<FolderCheck> {
    let picked = app.dialog().file().add_filter("Xbox 360 disc image", &["iso"]).blocking_pick_file()?;
    let path = picked.into_path().ok()?;
    Some(game_folder::check_folder(&path, &Registry::bundled()))
}

/// Checks a folder chosen earlier, so the launcher can confirm on start-up that it is still there
/// and still holds the game.
///
/// `async` for the same reason as `pick_game_folder`: hashing the executable reads ~20 MB, which
/// must not stall the window.
#[tauri::command]
async fn check_game_folder(path: String) -> FolderCheck {
    game_folder::check_folder(Path::new(&path), &Registry::bundled())
}

/// Paths of the config files under this app's data folder.
fn settings_paths(app: &tauri::AppHandle) -> Result<SettingsPaths, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(SettingsPaths::new(&dir))
}

/// Folder that holds the runtime executable and its `azura.toml` (see `runtime.rs`).
fn runtime_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("runtime"))
}

/// Folder for the runtime's shader cache, under the app data folder.
fn cache_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("cache"))
}

/// Folder that keeps the achievements read from each game build (see `achievements.rs`).
fn achievements_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("achievements"))
}

/// The player's achievements for the Achievements section, for the game in `game_folder`, with
/// their texts in `game_language` (an engine code such as "ESN"), else in the launcher's language
/// (`ui_locale`), else in English. The interface passes the folder and the language it shows,
/// because a change it has just made may not be saved yet. The first call for a game build has the
/// runtime read the achievements from the game (about a second); later calls read what it kept.
///
/// `async`: it hashes the game executable to know its build, and may run the runtime.
#[tauri::command]
async fn get_achievements(
    app: tauri::AppHandle,
    game_folder: Option<String>,
    game_language: Option<String>,
    ui_locale: String,
) -> Result<AchievementsState, String> {
    let Some(folder) = game_folder else {
        return Ok(AchievementsState::NoGame);
    };
    let FolderCheck::Ok { folder, version_id, .. } = game_folder::check_folder(Path::new(&folder), &Registry::bundled())
    else {
        return Ok(AchievementsState::NoGame);
    };
    let runtime = runtime_dir(&app)?;
    let export_dir = achievements_dir(&app)?.join(&version_id);
    let export = match achievements::read_export(&export_dir) {
        Some(export) => export,
        // No runtime yet, or one that needs an update: an older one may not know
        // --export_achievements and would start the game instead. The section asks for it to be
        // installed, as Play would do first.
        None if !runtime_current(&app) => return Ok(AchievementsState::NoRuntime),
        None => match achievements::export(&runtime, Path::new(&folder), &export_dir, None) {
            Ok(export) => export,
            Err(detail) => return Ok(AchievementsState::Unavailable { detail }),
        },
    };
    let saves = settings_paths(&app)?.saves_folder()?;
    // Each installed pack's own achievements (a pack's database also holds the game's and those of
    // the packs released before it, which are left out). A failed export leaves them out too, and so
    // does a runtime that needs an update (it may not know --export_achievements_from).
    let game_ids: std::collections::HashSet<u32> = export.achievements.iter().map(|exported| exported.id).collect();
    let pack_exports: Vec<(achievements::Export, std::path::PathBuf)> = dlc::installed_pack_achievements(&saves)
        .into_iter()
        .filter_map(|(pack, spa, ids)| {
            let pack_dir = export_dir.join(pack);
            achievements::read_export(&pack_dir)
                .or_else(|| {
                    runtime_current(&app)
                        .then(|| achievements::export(&runtime, Path::new(&folder), &pack_dir, Some(&spa)).ok())
                        .flatten()
                })
                .map(|mut pack_export| {
                    pack_export.achievements.retain(|exported| ids.contains(&exported.id) && !game_ids.contains(&exported.id));
                    (pack_export, pack_dir)
                })
        })
        .collect();
    let played = active_save(&app, &saves)?.folder;
    let unlocks = achievements::read_unlocks(&achievements::unlocks_path(&played, &export.title_id));
    let languages: Vec<&str> = game_language
        .as_deref()
        .and_then(achievements::text_language)
        .into_iter()
        .chain(std::iter::once(ui_locale.as_str()))
        .collect();
    let mut sources = vec![(&export, export_dir.as_path())];
    sources.extend(pack_exports.iter().map(|(pack_export, pack_dir)| (pack_export, pack_dir.as_path())));
    Ok(achievements::build_state(&sources, &unlocks, &languages))
}

/// Where the runtime comes from. A developer's explicit choice wins (`AZURA_RUNTIME_BUILD`, then
/// `AZURA_KIT`); then a project build, when the launcher runs from a checkout that has one; then
/// the player kit (bundled with the launcher, or the project's kit build), which is how players
/// get it.
enum RuntimeSource {
    Build(std::path::PathBuf),
    Kit(std::path::PathBuf),
    None,
}

fn runtime_source(app: &tauri::AppHandle) -> RuntimeSource {
    if std::env::var_os("AZURA_RUNTIME_BUILD").is_some() {
        if let Some(build) = install::find_build() {
            return RuntimeSource::Build(build);
        }
    }
    if std::env::var_os(builder::KIT_ENV).is_none() {
        if let Some(build) = install::find_build() {
            return RuntimeSource::Build(build);
        }
    }
    let resources = app.path().resource_dir().ok();
    builder::find_kit(resources.as_deref()).map(RuntimeSource::Kit).unwrap_or(RuntimeSource::None)
}

/// The game build in the saved game folder, for building the runtime from it: its folder and its
/// entry in the registry.
fn game_build(app: &tauri::AppHandle) -> Result<(std::path::PathBuf, versions::KnownVersion), builder::BuildError> {
    let settings = settings_paths(app).and_then(|paths| paths.load()).map_err(builder::BuildError::Io)?;
    let folder = settings.game_folder.ok_or(builder::BuildError::UnsupportedGame)?;
    let registry = Registry::bundled();
    let FolderCheck::Ok { folder, version_id, .. } = game_folder::check_folder(Path::new(&folder), &registry) else {
        return Err(builder::BuildError::UnsupportedGame);
    };
    let version = registry.versions.into_iter().find(|version| version.id == version_id).ok_or(builder::BuildError::UnsupportedGame)?;
    Ok((std::path::PathBuf::from(folder), version))
}

/// The work folder the runtime of a game build is built in.
fn work_dir(app: &tauri::AppHandle, version: &versions::KnownVersion) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("build").join(&version.id))
}

/// Reports whether the runtime is installed and whether it has to be installed again: from a
/// project build, when the build is newer; from the kit, when the installed runtime was not built
/// from this kit for the game in the saved folder.
#[tauri::command]
async fn get_runtime_status(app: tauri::AppHandle) -> Result<RuntimeStatus, String> {
    runtime_status(&app)
}

/// The runtime status get_runtime_status reports, for the commands that run the runtime too.
fn runtime_status(app: &tauri::AppHandle) -> Result<RuntimeStatus, String> {
    let dir = runtime_dir(app)?;
    match runtime_source(app) {
        RuntimeSource::Build(build) => {
            let mut status = install::status(&dir, Some(&build));
            // A published version built for Azura (DEV) stays until another is chosen in the
            // Development options: a newer build of the checkout is not offered over it.
            if cfg!(feature = "dev") && dev_versions::installed(&dir).is_some() {
                status.update_available = false;
            }
            Ok(status)
        }
        RuntimeSource::None => Ok(install::status(&dir, None)),
        RuntimeSource::Kit(kit) => {
            let mut status = install::status(&dir, None);
            status.source = "kit";
            status.build_found = true;
            let kind = match (builder::read_kit(&kit), game_build(app)) {
                (Ok(kit), Ok((_, version))) => {
                    let work = work_dir(app, &version)?;
                    let state = builder::read_state(&work);
                    // Installed means built here from the kit for this game: a runtime folder
                    // that holds an executable from elsewhere (a copied project build) is not.
                    status.installed &= state.as_ref().is_some_and(|state| state.xex_sha256 == version.xex_sha256);
                    let kept = state.as_ref().is_some_and(|state| builder::objects_kept(&work, state));
                    let compiler = toolchain::compiler_version().unwrap_or_default();
                    builder::update_kind(state.as_ref(), &kit.keys, &version.xex_sha256, &compiler, status.installed, kept)
                }
                _ => builder::UpdateKind::Build,
            };
            apply_kit_update_kind(&mut status, kind);
            Ok(status)
        }
    }
}

/// Records in a kit runtime's status what bringing it up to date with the kit takes.
fn apply_kit_update_kind(status: &mut RuntimeStatus, kind: builder::UpdateKind) {
    status.update_available = kind != builder::UpdateKind::None;
    status.update_kind = match kind {
        builder::UpdateKind::None => None,
        builder::UpdateKind::Link => Some("link"),
        builder::UpdateKind::Build => Some("build"),
    };
}

/// Only one runtime build runs at a time.
static BUILDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Installs (or updates) the runtime: copies a project build (see `install.rs`), or builds it here
/// from the player kit and the player's default.xex (see `builder.rs`), sending its progress as
/// `runtime-build-progress` events. `async`: a build takes minutes.
#[tauri::command]
async fn install_runtime(
    app: tauri::AppHandle,
    process: tauri::State<'_, GameProcess>,
) -> Result<RuntimeStatus, builder::BuildError> {
    if process.is_running() {
        return Err(builder::BuildError::AlreadyRunning);
    }
    build_runtime(&app).await?;
    get_runtime_status(app).await.map_err(builder::BuildError::Io)
}

/// Copies or builds the runtime from where it comes from (`install_runtime`).
async fn build_runtime(app: &tauri::AppHandle) -> Result<(), builder::BuildError> {
    let _apart = without_preparation(app);
    let dir = runtime_dir(app).map_err(builder::BuildError::Io)?;
    match runtime_source(app) {
        RuntimeSource::Build(build) => {
            install::install(&build, &dir).map_err(builder::BuildError::Io)?;
            dev_versions::clear_installed(&dir).map_err(builder::BuildError::Io)?;
        }
        RuntimeSource::Kit(kit) => {
            let (game, version) = game_build(app)?;
            let work = work_dir(app, &version).map_err(builder::BuildError::Io)?;
            let events = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let folders = builder::BuildFolders { kit: &kit, game: &game, work: &work, runtime: &dir };
                builder::build(&folders, &version.manifest, &version.xex_sha256, &events, &BUILDING)
            })
            .await
            .map_err(|e| builder::BuildError::Io(e.to_string()))??;
        }
        RuntimeSource::None => return Err(builder::BuildError::NoKit),
    }
    Ok(())
}

/// After a launcher update (`updater::resume`, in the update window's Game step): rebuilds or
/// relinks the runtime from the new kit when the one installed was not built from it, so Play is
/// ready when the launcher shows. Nothing to do without a kit, or without a known game in the saved
/// folder (Play then asks for the game as usual). Resolves to whether it built.
pub(crate) async fn prepare_runtime_after_update(app: &tauri::AppHandle) -> Result<bool, builder::BuildError> {
    let status = runtime_status(app).map_err(builder::BuildError::Io)?;
    let game_known = || match game_build(app) {
        Ok(_) => true,
        Err(error) => {
            log::info!("No known game in the saved folder: the runtime is prepared when Play has one ({error:?}).");
            false
        }
    };
    let Some(preparation) = preparation_after_update(&status, game_known) else {
        return Ok(false);
    };
    log::info!("Preparing the runtime from the new kit ({preparation}).");
    build_runtime(app).await.map(|()| true)
}

/// What a launcher update's Game step does with the runtime described by `status`: `None` when it
/// leaves it alone, else what preparing it takes, for the log ("build", "link", or "update" /
/// "first build" when the status does not say). Only a runtime built from the kit is prepared, and
/// only when it is missing or was not built from this kit; `game_known` (whether the saved folder
/// holds a known game, which the build needs) is asked only then.
fn preparation_after_update(status: &RuntimeStatus, game_known: impl FnOnce() -> bool) -> Option<&'static str> {
    let needed = status.source == "kit" && status.build_found && (!status.installed || status.update_available);
    if !needed || !game_known() {
        return None;
    }
    Some(status.update_kind.unwrap_or(if status.installed { "update" } else { "first build" }))
}

/// Shows a failed build's log in the system's file manager. Only a `build.log` inside the
/// launcher's build folder is shown: the path comes from the interface.
#[tauri::command]
async fn show_build_log(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let builds = app.path().app_data_dir().map_err(|e| e.to_string())?.join("build");
    let log = std::path::PathBuf::from(&path).canonicalize().map_err(|e| e.to_string())?;
    let builds = builds.canonicalize().map_err(|e| e.to_string())?;
    if !log.starts_with(&builds) || log.file_name().and_then(|name| name.to_str()) != Some("build.log") {
        return Err(format!("not a build log: {path}"));
    }
    reveal(&log)
}

/// Shows `path` in the system's file manager: selected on macOS and Windows, its folder on Linux.
fn reveal(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg("-R").arg(path).status();
    // Explorer opens the folder with the file selected; it exits with 1 even when it does.
    #[cfg(windows)]
    let status = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).status();
    #[cfg(not(any(target_os = "macos", windows)))]
    let status = host_env::use_host_env(&mut std::process::Command::new("xdg-open"))
        .arg(path.parent().unwrap_or(path))
        .status();
    status.map(|_| ()).map_err(|e| e.to_string())
}

/// Starts the game with the chosen saves folder. Its output and its end arrive as `game-output`
/// and `game-exit` events.
/// With `join_code` (a friend's room or an invitation's), the game joins that room once its main
/// menu is up (`alboria_join_code`, script_hooks.cpp). With `other_save` it opens the save here that
/// nobody owns, for this run only, in system link and with nothing asked about the account.
#[tauri::command]
async fn launch_game(
    app: tauri::AppHandle,
    process: tauri::State<'_, GameProcess>,
    join_code: Option<String>,
    offline: Option<bool>,
    other_save: Option<bool>,
) -> Result<(), LaunchError> {
    let whose = if other_save.unwrap_or(false) { PlayedSave::Nobodys } else { PlayedSave::Players };
    let mut args = launch_args(join_code.as_deref(), offline.unwrap_or(false), whose)?;
    args.extend(client_arg(env!("CARGO_PKG_VERSION")));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let answer = match whose {
        PlayedSave::Players => answer_for_play(&app).await,
        PlayedSave::Nobodys => None,
    };
    play(app, &process, &args, answer.as_ref(), whose)
}

/// Which save a start of the game opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayedSave {
    /// The one of who plays (`active_save`).
    Players,
    /// The one here that nobody owns, beside the account's.
    Nobodys,
}

/// The save here that nobody owns, for the game to open it. An error when it is gone: the runtime would
/// make a new one.
fn nobodys_save(saves: &Path) -> Result<save_accounts::Active, LaunchError> {
    let found = save_accounts::nobodys(saves).map_err(|e| LaunchError::SavesUnavailable(e.to_string()))?;
    found.ok_or_else(|| LaunchError::SavesUnavailable("there is no other save on this computer".into()))
}

/// How the progress of the account that plays is now, for the game to go on from it: asked only when the
/// installed runtime keeps it and the save here goes with it. The start waits for it at most
/// `progress::PLAY_WAIT`.
async fn answer_for_play(app: &tauri::AppHandle) -> Option<save_accounts::Answer> {
    let paths = settings_paths(app).ok()?;
    let account = paths.playing_account().ok()??;
    let active = active_save(app, &paths.saves_folder().ok()?).ok()?;
    ask_for_play(keeps_progress(app), account, &active, |route: String| async move {
        let (identity, gamertag) = (alboria_identity(app).ok()?, alboria_gamertag(app).ok()?);
        let alboria = app.state::<Alboria>();
        let request = alboria.request_of(account, &identity, &gamertag, &route, None);
        progress::answer_for_play(progress::PLAY_WAIT, request).await
    })
    .await
}

/// What `ask` says to the route of the progress of `account`, for the save `active`. Nothing is asked with a
/// runtime that does not keep the progress (`keeps`), nor for a save that does not go with it.
async fn ask_for_play<Asked: Future<Output = Option<save_accounts::Said>>>(
    keeps: bool,
    account: u64,
    active: &save_accounts::Active,
    ask: impl FnOnce(String) -> Asked,
) -> Option<save_accounts::Answer> {
    if !keeps || !active.goes_with(account) {
        return None;
    }
    // Before anything is asked, so that no older one stays whatever happens from here on.
    if let Err(error) = save_accounts::put_answer(active, None) {
        log::warn!("The last answer about the account's progress is still in the save: {}", error.kind());
    }
    let stream = save_accounts::stream_of(&active.folder);
    let said = ask(progress::state_route(stream.as_deref())).await?;
    Some(save_accounts::Answer { account, stream, said })
}

/// The `client` string the game sends to Alboria (`alboria_client`), from this launcher's own
/// version (`azura/0.7.5`, or `azura/0.7.5-test.2` for a test build). The service requires the
/// latest release by it and puts a test build only with the same build (alboria-notes:
/// release-channels.md). The command line wins over the kit's `azura.toml`, whose stamp drops
/// anything after the first dash, so a promoted kit reports the launcher that carries it.
///
/// The development launcher passes none: it runs a runtime built from a local checkout, not the
/// kit of its own version, so its version would say nothing true about that runtime; the game keeps
/// what its own settings say, as before.
fn client_arg(launcher_version: &str) -> Option<String> {
    (!cfg!(feature = "dev")).then(|| format!("--alboria_client=azura/{launcher_version}"))
}

/// The game's arguments for Play: the room to join, if any, and with `offline` (a newer launcher
/// was found and not installed) system link instead of online, as the Alboria server only takes
/// the newest version. The save that nobody owns is played in system link too, and joins no room. The
/// command line overrides the `network_mode` in the game's settings for this run only.
fn launch_args(join_code: Option<&str>, offline: bool, whose: PlayedSave) -> Result<Vec<String>, LaunchError> {
    let nobodys = whose == PlayedSave::Nobodys;
    if nobodys && join_code.is_some() {
        return Err(LaunchError::StartFailed("a room is joined only with the account's save".into()));
    }
    let mut args = Vec::new();
    if let Some(code) = join_code {
        if !room_code_valid(code) {
            return Err(LaunchError::StartFailed(format!("not a room code: {code}")));
        }
        args.push(format!("--alboria_join_code={code}"));
    }
    if offline || nobodys {
        args.push("--network_mode=system_link".to_owned());
    }
    Ok(args)
}

/// Starts the game with `extra` arguments and the service's `answer` in its save, then minimizes the
/// launcher when the player asked for that: minimized, its window is not drawn while the game runs, and it
/// comes back when the game ends (GameEvents::exit in runtime.rs).
fn play(
    app: tauri::AppHandle,
    process: &GameProcess,
    extra: &[&str],
    answer: Option<&save_accounts::Answer>,
    whose: PlayedSave,
) -> Result<(), LaunchError> {
    // The development launcher sends the game to the Alboria it chose (dev_server); the published
    // one leaves the game on production, its default.
    let mut args: Vec<String> = extra.iter().map(|arg| arg.to_string()).collect();
    if cfg!(feature = "dev") {
        args.extend(dev_launch_args(&app.state::<Alboria>().base(), DEV_GAME_SOUND.load(Ordering::Relaxed)));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    start_runtime(app.clone(), process, &args, answer, whose)?;
    let minimize = settings_paths(&app).and_then(|paths| paths.load()).is_ok_and(|settings| settings.minimize_while_playing);
    if minimize {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.minimize();
        }
    }
    Ok(())
}

// --- The development launcher's options for the game -------------------------------------------

/// Azura (DEV) only: whether the game starts with sound. Off each time the launcher opens, so test
/// runs are silent unless the player turns it on; kept in memory only, never saved, so the next
/// launcher starts muted again. The published launcher never reads it.
static DEV_GAME_SOUND: AtomicBool = AtomicBool::new(false);

/// The arguments Azura (DEV) adds to every start of the game: the Alboria server it chose and the
/// runtime's mute (`audio_mute`, which silences the game and Alboria's sounds alike), always with an
/// explicit value. The command line overrides azura.toml for this run only, so the option decides
/// the sound even when the game's own settings saved `audio_mute = true`, and those settings stay
/// as they are.
fn dev_launch_args(api_url: &str, sound: bool) -> Vec<String> {
    vec![format!("--alboria_api_url={api_url}"), format!("--audio_mute={}", !sound)]
}

/// Whether the game starts with sound (Development options in Azura (DEV)); always off in the
/// published launcher, which has no such option.
#[tauri::command]
fn dev_game_sound() -> bool {
    cfg!(feature = "dev") && DEV_GAME_SOUND.load(Ordering::Relaxed)
}

/// Development launcher only: the game starts with sound (`on`) or muted from its next start until
/// the launcher closes.
#[tauri::command]
fn dev_game_sound_set(on: bool) -> Result<bool, String> {
    if !cfg!(feature = "dev") {
        return Err("only the development launcher chooses the game's sound".into());
    }
    DEV_GAME_SOUND.store(on, Ordering::Relaxed);
    Ok(on)
}

// --- The development launcher's Alboria server ------------------------------------------------

/// The Alboria server `npm run local` starts (alboria-server, scripts/local.ts).
const LOCAL_API_URL: &str = "http://127.0.0.1:8080";
/// Where the development launcher keeps its choice, in its app data folder: `local`, `production`
/// or an address. Its own file, apart from the settings the interface saves.
const DEV_SERVER_FILE: &str = "alboria-server.txt";

/// The Alboria server the development launcher talks to: its choice and the address it means.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DevServer {
    /// Whether this is the development launcher; the published one has no choice.
    dev: bool,
    /// `local`, `production` or `other`.
    choice: String,
    url: String,
}

/// The server `saved` (the file's contents, or nothing) chooses: Local by default.
fn dev_server_from(saved: Option<&str>) -> DevServer {
    let saved = saved.map(str::trim).unwrap_or_default();
    let (choice, url) = match saved {
        "production" => ("production", alboria::DEFAULT_API_URL.to_string()),
        url if server_url_valid(url) => ("other", url.trim_end_matches('/').to_string()),
        _ => ("local", LOCAL_API_URL.to_string()),
    };
    DevServer { dev: true, choice: choice.into(), url }
}

/// Whether `url` can be a server's address: http or https, a host, no spaces.
fn server_url_valid(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && url.len() <= 200
        && url.split("://").nth(1).is_some_and(|rest| !rest.is_empty())
        && !url.chars().any(char::is_whitespace)
}

fn dev_server_file(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join(DEV_SERVER_FILE))
}

/// The Alboria server this launcher talks to (Account › Development in the development launcher).
#[tauri::command]
fn alboria_server(app: tauri::AppHandle, alboria: tauri::State<'_, Alboria>) -> DevServer {
    if !cfg!(feature = "dev") {
        return DevServer { dev: false, choice: "production".into(), url: alboria.base() };
    }
    let saved = dev_server_file(&app).ok().and_then(|file| std::fs::read_to_string(file).ok());
    dev_server_from(saved.as_deref())
}

/// Development launcher only: talks to `choice` (`local`, `production` or an address) from now on,
/// signed out, and remembers it. The game gets the same server the next time it starts.
#[tauri::command]
fn alboria_server_set(app: tauri::AppHandle, alboria: tauri::State<'_, Alboria>, choice: String) -> Result<DevServer, String> {
    if !cfg!(feature = "dev") {
        return Err("only the development launcher chooses its Alboria server".into());
    }
    let choice = choice.trim();
    if !["local", "production"].contains(&choice) && !server_url_valid(choice) {
        return Err(format!("not a server: {choice}"));
    }
    let file = dev_server_file(&app)?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, choice).map_err(|e| e.to_string())?;
    let server = dev_server_from(Some(choice));
    alboria.set_base(server.url.clone());
    Ok(server)
}

// --- The development launcher's published versions ---------------------------------------------

/// Event with each step of a development build of a published version (dev_install_version).
const DEV_VERSION_EVENT: &str = "dev-version-progress";

/// Which runtime Azura (DEV) has installed: a published version built here with the development
/// tools (dev_versions.rs), or, without one, the checkout's build.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DevRuntime {
    /// Whether this is the development launcher; the published one has no such choice.
    dev: bool,
    installed: Option<dev_versions::Published>,
}

/// The development build's log of `channel`, in the launcher's build folder (so show_build_log
/// can show it).
fn dev_version_log(app: &tauri::AppHandle, channel: dev_versions::Channel) -> Result<std::path::PathBuf, String> {
    let name = if channel == dev_versions::Channel::Test { "dev-test" } else { "dev-release" };
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("build").join(name).join("build.log"))
}

/// The runtime Azura (DEV) has installed (Development options).
#[tauri::command]
fn dev_runtime_version(app: tauri::AppHandle) -> DevRuntime {
    if !cfg!(feature = "dev") {
        return DevRuntime { dev: false, installed: None };
    }
    DevRuntime { dev: true, installed: runtime_dir(&app).ok().and_then(|dir| dev_versions::installed(&dir)) }
}

/// Development launcher only: builds the latest version of `channel` (`test` or `release`) from its
/// Azura commit with the development tools and installs it, sending each step as
/// `dev-version-progress` events. `async`: the first build of a channel takes a long while.
#[tauri::command]
async fn dev_install_version(
    app: tauri::AppHandle,
    process: tauri::State<'_, GameProcess>,
    channel: String,
) -> Result<dev_versions::Published, String> {
    if !cfg!(feature = "dev") {
        return Err("only the development launcher builds published versions".into());
    }
    if process.is_running() {
        return Err("close the game first".into());
    }
    let channel = dev_versions::Channel::parse(&channel)?;
    if BUILDING.swap(true, Ordering::SeqCst) {
        return Err("a runtime build is already running".into());
    }
    let _apart = without_preparation(&app);
    let result = dev_install_version_now(&app, channel).await;
    BUILDING.store(false, Ordering::SeqCst);
    if let Err(error) = &result {
        log::warn!("Development build of the latest {channel:?} version failed: {error}");
    }
    result
}

async fn dev_install_version_now(app: &tauri::AppHandle, channel: dev_versions::Channel) -> Result<dev_versions::Published, String> {
    let step = |text: String| {
        let _ = app.emit(DEV_VERSION_EVENT, text);
    };
    step("Asking for the latest version".into());
    let published = dev_versions::latest(channel).await?;
    step(format!("{} ({})", published.version, published.revision));
    let project = install::built_in_project();
    let log = dev_version_log(app, channel)?;
    let runtime = runtime_dir(app)?;
    let events = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let step = |text: &str| {
            let _ = events.emit(DEV_VERSION_EVENT, text.to_string());
        };
        let started = std::time::Instant::now();
        let (build, published) = dev_versions::build(&project, &published, &log, &step)?;
        log::info!("Development build of {} ({}) took {} s.", published.version, published.revision, started.elapsed().as_secs());
        step("Installing");
        install::install(&build, &runtime)?;
        dev_versions::mark_installed(&runtime, &published)?;
        Ok(published)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The file in the saves folder (the runtime's user data) where the launcher leaves a room code
/// for a running game to join; the runtime reads and deletes it (script_hooks.cpp).
const JOIN_REQUEST_FILE: &str = "alboria-join-request.txt";

/// Whether `code` looks like a room code: 8 to 16 letters, digits and dashes.
fn room_code_valid(code: &str) -> bool {
    (8..=16).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Asks the running game to join the room `code` (a friend's room, or an invitation's, from
/// Alboria): the code is left in the saves folder, and the game joins once it is at its main menu.
/// Joining is the game's own: the launcher takes no place in the room. With the game closed,
/// launch_game takes the code instead.
#[tauri::command]
async fn join_room(app: tauri::AppHandle, process: tauri::State<'_, GameProcess>, code: String) -> Result<(), LaunchError> {
    if !room_code_valid(&code) {
        return Err(LaunchError::StartFailed(format!("not a room code: {code}")));
    }
    if !process.is_running() {
        return Err(LaunchError::StartFailed("the game is not running".into()));
    }
    let saves = settings_paths(&app).and_then(|paths| paths.saves_folder()).map_err(LaunchError::SavesUnavailable)?;
    // Written whole and then renamed, so the game never reads half a code.
    let partial = saves.join(format!("{JOIN_REQUEST_FILE}.part"));
    std::fs::write(&partial, &code)
        .and_then(|()| std::fs::rename(&partial, saves.join(JOIN_REQUEST_FILE)))
        .map_err(|e| LaunchError::StartFailed(e.to_string()))
}

/// The friends' requests the interface may send (alboria-notes:azura/alboria-relay.md, section
/// 4.7), and the report one: any other path is refused, so the interface reaches nothing else of
/// the account.
const FRIENDS_PATHS: &[&str] = &[
    "/v1/friends",
    "/v1/friends/request",
    "/v1/friends/accept",
    "/v1/friends/availability",
    "/v1/friends/decline",
    "/v1/friends/cancel",
    "/v1/friends/remove",
    "/v1/friends/favourite",
    "/v1/friends/block",
    "/v1/friends/unblock",
    "/v1/friends/room",
    "/v1/invitations",
    "/v1/invitations/room",
    "/v1/invitations/decline",
    "/v1/reports",
];

/// A friends' request (`path` one of FRIENDS_PATHS) of the signed-in account; the service's answer.
#[tauri::command]
async fn alboria_friends(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    path: String,
    body: serde_json::Value,
) -> Result<serde_json::Value, AlboriaError> {
    if !FRIENDS_PATHS.contains(&path.as_str()) {
        return Err(AlboriaError::local_error("bad_request", format!("not a friends request: {path}")));
    }
    alboria_account_request(&app, &alboria, &path, body).await
}

/// The events channel's task: which run is current, so a stopped one ends and a new one starts clean.
#[derive(Default)]
struct AlboriaEvents {
    run: std::sync::atomic::AtomicU64,
}

/// The event the interface hears each service event on (`{ event, data }`), and whether the
/// channel is open (`{ connected }`).
const SERVICE_EVENT: &str = "alboria-event";
const SERVICE_EVENTS_STATE: &str = "alboria-events-state";

/// Opens Alboria's events channel and keeps it open (section 4.7): each event goes to the interface
/// as `alboria-event`. When it closes (the token ran out, the network dropped, the service
/// restarted) it opens again, waiting longer each time it fails, up to a minute. Starting again
/// replaces the running one; alboria_events_stop ends it.
#[tauri::command]
fn alboria_events_start(app: tauri::AppHandle, events: tauri::State<'_, AlboriaEvents>) {
    use std::sync::atomic::Ordering;
    let run = events.run.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(async move {
        let current = || app.state::<AlboriaEvents>().run.load(Ordering::SeqCst) == run;
        let mut wait = std::time::Duration::from_secs(2);
        while current() {
            let opened = match (alboria_identity(&app), alboria_gamertag(&app)) {
                (Ok(identity), Ok(gamertag)) => app.state::<Alboria>().open_events(&identity, &gamertag).await,
                (Err(error), _) | (_, Err(error)) => Err(error),
            };
            match opened {
                Ok(mut response) => {
                    let _ = app.emit(SERVICE_EVENTS_STATE, serde_json::json!({ "connected": true }));
                    wait = std::time::Duration::from_secs(2);
                    let mut stream = alboria::EventStream::default();
                    while current() {
                        match response.chunk().await {
                            Ok(Some(chunk)) => {
                                for event in stream.push(&chunk) {
                                    let _ = app.emit(SERVICE_EVENT, event);
                                }
                            }
                            _ => break,
                        }
                    }
                    let _ = app.emit(SERVICE_EVENTS_STATE, serde_json::json!({ "connected": false }));
                }
                Err(error) => {
                    log::info!("Alboria's events channel did not open: {} {}", error.error, error.message);
                    wait = (wait * 2).min(std::time::Duration::from_secs(60));
                }
            }
            if current() {
                tokio::time::sleep(wait).await;
            }
        }
    });
}

/// Ends the events channel (the player signed out or chose a local account).
#[tauri::command]
fn alboria_events_stop(events: tauri::State<'_, AlboriaEvents>) {
    events.run.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

// --- The level images' upscale (level_images.rs) ------------------------------------------------

/// Event with each picture the upscale makes ({ done, total }).
const LEVEL_IMAGES_PROGRESS_EVENT: &str = "level-images-progress";

/// Whether the level images' upscale is running, and the player's request to stop it. The step and
/// the game never run together: the step refuses to start while the game runs, and the game while
/// the step runs.
#[derive(Default)]
struct LevelImageStep {
    running: AtomicBool,
    cancel: AtomicBool,
}

/// Clears `running` when the step ends, however it ends.
struct StepRunning<'a>(&'a AtomicBool);

impl Drop for StepRunning<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Whether this platform's upscaler ships with this launcher, and how many pictures the last step
/// left made: the interface offers the step after an install, an update or a new pack.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LevelImagesState {
    available: bool,
    running: bool,
    made: usize,
}

#[tauri::command]
async fn level_images_state(app: tauri::AppHandle, step: tauri::State<'_, LevelImageStep>) -> Result<LevelImagesState, String> {
    let resources = app.path().resource_dir().map_err(|e| e.to_string())?;
    let saves = settings_paths(&app)?.saves_folder()?;
    let manifest = level_images::read_manifest(&saves.join(level_images::GENERATED_FOLDER));
    Ok(LevelImagesState {
        available: level_images::Engine::for_platform(&resources).is_present(),
        running: step.running.load(Ordering::SeqCst),
        made: manifest.textures.len(),
    })
}

/// The installation step that upscales the game's level images (see level_images.rs). It reports
/// each picture as `level-images-progress` and returns how it ended; a cancelled step keeps what it
/// made and the next one goes on from there.
#[tauri::command]
async fn upscale_level_images(
    app: tauri::AppHandle,
    process: tauri::State<'_, GameProcess>,
    step: tauri::State<'_, LevelImageStep>,
) -> Result<level_images::Outcome, String> {
    if process.is_running() {
        return Err("the game is running".into());
    }
    // The step runs the installed runtime: never one that is being built, nor one older than the
    // launcher's kit, which may not know the export option and would start the game instead.
    let status = runtime_status(&app)?;
    if let Some(reason) = level_images_refusal(BUILDING.load(Ordering::SeqCst), &status) {
        log::info!("level images: not started, {reason}");
        return Err(reason.into());
    }
    if step.running.swap(true, Ordering::SeqCst) {
        return Err("the level images are already being upscaled".into());
    }
    let _apart = without_preparation(&app);
    let _running = StepRunning(&step.running);
    step.cancel.store(false, Ordering::SeqCst);
    let resources = app.path().resource_dir().map_err(|e| e.to_string())?;
    let paths = settings_paths(&app)?;
    let game = paths.load()?.game_folder.map(std::path::PathBuf::from).ok_or("no game folder is chosen")?;
    let saves = paths.saves_folder()?;
    let runtime = runtime_dir(&app)?;
    let scratch = cache_dir(&app)?.join("level-images");
    let folders = level_images::StepFolders { runtime_dir: &runtime, game: &game, saves: &saves, scratch: &scratch };
    let engine = level_images::Engine::for_platform(&resources);
    let outcome = level_images::run_step(&folders, &engine, &step.cancel, |progress| {
        let _ = app.emit(LEVEL_IMAGES_PROGRESS_EVENT, progress);
    })?;
    log::info!(
        "level images: {} of {} ready, {} made, {} failed{} in {:.1} s",
        outcome.done,
        outcome.total,
        outcome.made,
        outcome.failed,
        if outcome.cancelled { ", cancelled" } else { "" },
        outcome.seconds
    );
    Ok(outcome)
}

/// Why the level images' upscale must not run the installed runtime now, or `None` when it may.
/// `building` is whether a runtime build runs ([`BUILDING`]); `status` is the runtime as
/// `runtime_status` reports it. The step needs a runtime that is installed and current: from the
/// kit, one built from this launcher's kit for the game in the saved folder; from a project build,
/// the newest one. An older runtime may not know `--export_level_images` and start the game.
fn level_images_refusal(building: bool, status: &RuntimeStatus) -> Option<&'static str> {
    if building {
        Some("a runtime build is under way: the level images wait for it")
    } else if !status.installed {
        Some("the runtime is not installed")
    } else if status.update_available {
        Some("the installed runtime is older than the launcher's: it has to be built again first")
    } else {
        None
    }
}

/// Stops the level images' upscale after the picture in progress (which is dropped).
#[tauri::command]
fn cancel_level_images(step: tauri::State<'_, LevelImageStep>) {
    step.cancel.store(true, Ordering::SeqCst);
}

/// Starts the runtime as the game, with `extra` arguments, on the save that `whose` says, which holds
/// `answer` (`save_accounts::put_answer`) and none of an earlier start.
fn start_runtime(
    app: tauri::AppHandle,
    process: &GameProcess,
    extra: &[&str],
    answer: Option<&save_accounts::Answer>,
    whose: PlayedSave,
) -> Result<(), LaunchError> {
    // The level images' upscale is an installation step: the game waits for it.
    if app.state::<LevelImageStep>().running.load(Ordering::SeqCst) {
        return Err(LaunchError::StartFailed("the level images are still being upscaled".into()));
    }
    // The worker is gone before the game starts (prepare.rs). From then on the game itself keeps it
    // away, and its end lets the launcher look again (GameEvents::exit).
    let _apart = without_preparation(&app);
    let runtime = runtime_dir(&app).map_err(LaunchError::StartFailed)?;
    let cache = cache_dir(&app).map_err(LaunchError::StartFailed)?;
    let paths = settings_paths(&app).map_err(LaunchError::StartFailed)?;
    // The runtime reads the render resolution from render_resolution only.
    paths.migrate_render_resolution().map_err(LaunchError::StartFailed)?;
    let game = paths.load().map_err(LaunchError::StartFailed)?.game_folder.map(std::path::PathBuf::from);
    let saves = paths.saves_folder().map_err(LaunchError::SavesUnavailable)?;
    // Until the game runs, nothing in the launcher changes the saves; and it never starts on a save
    // that was left half replaced.
    let _held = saves::hold(&saves).map_err(|error| match error {
        SavesError::GameRunning(_) => LaunchError::AlreadyRunning,
        error => LaunchError::SavesUnavailable(format!("{error:?}")),
    })?;
    save_accounts::recover_all(&saves).map_err(|e| LaunchError::SavesUnavailable(e.to_string()))?;
    saves::prepare(&saves, &cache).map_err(|e| LaunchError::SavesUnavailable(format!("{e:?}")))?;
    let folders = LaunchFolders { runtime: &runtime, game: game.as_deref(), saves: &saves, cache: &cache };
    // The chosen graphics card, checked against the cards present (on Linux; macOS has one).
    let chosen = paths.load().map_err(LaunchError::StartFailed)?.gpu;
    let devices = if chosen.is_some() && !cfg!(target_os = "macos") {
        gpus::list_from_runtime(&runtime).ok().map(|list| list.devices)
    } else {
        None
    };
    let gpu = gpus::launch_choice(chosen.as_deref(), devices.as_deref(), gpus::prime_offload_available());
    if gpu.chosen_missing {
        let _ = app.emit(GPU_MISSING_EVENT, ());
    }
    // Whose save the game opens. A runtime that does not know the option has only the first one.
    let argument = if save_accounts::supported(&runtime) {
        settle_without_progress(&app, &runtime, &saves).map_err(LaunchError::SavesUnavailable)?;
        // Looked at again: the player may have changed accounts while the service answered.
        let active = match whose {
            PlayedSave::Players => active_save(&app, &saves).map_err(LaunchError::SavesUnavailable)?,
            PlayedSave::Nobodys => nobodys_save(&saves)?,
        };
        if let Err(error) = save_accounts::put_answer(&active, answer) {
            log::warn!("The answer about the account's progress is not in the save: {}", error.kind());
        }
        Some(active.argument())
    } else if whose == PlayedSave::Nobodys {
        return Err(LaunchError::SavesUnavailable("this game has one save for everybody".into()));
    } else {
        None
    };
    let release = save_accounts::release_argument(&runtime, &progress_build(&runtime));
    let progress = save_accounts::progress_argument(&runtime);
    let extra: Vec<&str> = extra.iter().copied().chain(argument.as_deref()).chain(progress).chain(release.as_deref()).collect();
    process.launch_with(app.clone(), &folders, &gpu, &extra)?;
    // Who plays that save knows of it: the window that tells it does not come again.
    if whose == PlayedSave::Nobodys
        && let Ok(Some(account)) = paths.playing_account()
        && let Err(error) = save_accounts::tell_other_of(&saves, account)
    {
        log::warn!("That the player knows of the other save is not noted: {}", error.kind());
    }
    Ok(())
}

/// The build that this launcher and the game started by it, with the runtime in `runtime`, say they are
/// when they write the account's progress.
fn progress_build(runtime: &std::path::Path) -> String {
    save_accounts::game_version(runtime, env!("CARGO_PKG_VERSION"), cfg!(feature = "dev"))
}

/// The downloadable content installed in the saves folder, and whether RAAM's Shadow can be
/// played. `async`: it hashes the game's script package, which takes a moment.
#[tauri::command]
async fn dlc_state(app: tauri::AppHandle) -> Result<dlc::DlcState, String> {
    let paths = settings_paths(&app)?;
    let game = paths.load()?.game_folder.map(std::path::PathBuf::from);
    let saves = paths.saves_folder()?;
    let runtime = runtime_dir(&app)?;
    Ok(dlc::state(&runtime, game.as_deref(), &saves, runtime_current(&app)))
}

/// Whether the runtime is installed and needs no update, by the same check as Play (a project build,
/// or the launcher's kit): an older runtime may not know the one-off tasks the launcher asks of it
/// (--install_content, --make_dlc_patch, --export_achievements_from) and would start the game
/// instead. Play installs the newer one first.
fn runtime_current(app: &tauri::AppHandle) -> bool {
    runtime_status(app).is_ok_and(|status| status.installed && !status.update_available)
}

/// Installs a downloadable content package the player chose into the saves folder. Returns its
/// name.
#[tauri::command]
async fn install_dlc(app: tauri::AppHandle, package: String) -> Result<String, String> {
    let paths = settings_paths(&app)?;
    let game = paths.load()?.game_folder.map(std::path::PathBuf::from).ok_or("no game folder")?;
    let saves = paths.saves_folder()?;
    let runtime = runtime_dir(&app)?;
    if !runtime_current(&app) {
        return Err("the runtime needs its update first (Play installs it)".into());
    }
    let _apart = without_preparation(&app);
    dlc::install(&runtime, &game, &saves, std::path::Path::new(&package))
}

/// Removes an installed downloadable content of the catalogue (only the folder its package made).
#[tauri::command]
async fn remove_dlc(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let saves = settings_paths(&app)?.saves_folder()?;
    let _apart = without_preparation(&app);
    dlc::remove(&saves, &id)
}

/// Event sent when the chosen graphics card is not in the computer any more, before the game starts
/// with the automatic choice.
const GPU_MISSING_EVENT: &str = "gpu-missing";

/// Lists the graphics cards the game can run on, for the choice in the Graphics options (empty on
/// macOS). `async`: it runs the runtime, which takes a moment.
#[tauri::command]
async fn list_gpus(app: tauri::AppHandle) -> Result<gpus::GpuList, String> {
    gpus::list(&runtime_dir(&app)?)
}

/// The launcher's backups of the saves.
fn save_backups(app: &tauri::AppHandle) -> Result<save_backups::Store, SavesError> {
    let app_data = app.path().app_data_dir().map_err(|e| SavesError::Io(e.to_string()))?;
    Ok(save_backups::Store::new(&app_data))
}

/// What the service last said of an account's progress, with the account's id, until the launcher
/// closes. Nothing while it has not answered.
#[derive(Default)]
struct KnownStanding(std::sync::Mutex<Option<(u64, Standing)>>);

impl KnownStanding {
    fn of(&self, account: Option<u64>) -> Option<Standing> {
        let known = *self.0.lock().unwrap();
        known.filter(|(id, _)| Some(*id) == account).map(|(_, standing)| standing)
    }
}

/// The save the game opens now in the saves folder `saves` (`save_accounts.rs`): always the first one
/// while the installed runtime has no others.
fn active_save(app: &tauri::AppHandle, saves: &Path) -> Result<save_accounts::Active, String> {
    let separate = runtime_dir(app).is_ok_and(|runtime| save_accounts::supported(&runtime));
    if !separate {
        let first = save_accounts::saves_in(saves).map_err(|e| e.to_string())?.swap_remove(0);
        return Ok(save_accounts::Active { folder: first.folder, player: None, owner: first.owner });
    }
    let account = settings_paths(app)?.playing_account()?;
    let standing = if keeps_progress(app) { app.state::<KnownStanding>().of(account) } else { Some(Standing::NotStarted) };
    save_accounts::active(saves, account, standing).map_err(|e| e.to_string())
}

/// Whether the installed runtime keeps the save with the account's progress.
fn keeps_progress(app: &tauri::AppHandle) -> bool {
    runtime_dir(app).is_ok_and(|runtime| save_accounts::keeps_progress(&runtime))
}

/// Settles which save the account plays when the runtime has one for each account and does not keep its
/// progress: then nothing is asked of the service, which settles it otherwise. The saves are held.
fn settle_without_progress(app: &tauri::AppHandle, runtime: &Path, saves: &Path) -> Result<(), String> {
    if !save_accounts::supported(runtime) || save_accounts::keeps_progress(runtime) {
        return Ok(());
    }
    let Some(account) = settings_paths(app)?.playing_account()? else {
        return Ok(());
    };
    // A game that runs on them has its save already.
    if save_accounts::none_in_use(saves).is_ok() {
        save_accounts::settle_here(saves, account).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// What the interface asks about the account's progress and the save here (`account_save.rs`).
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum ProgressStep {
    Look,
    /// The player closed the notice of what is sent.
    Told,
    Choose,
    Join,
    /// Keeps the save here when the account's progress went back to an older state.
    Keep,
    /// Leaves the save here for another account.
    Leave,
    Erase,
    /// The player was told of what was taken off the account's progress, by the team or by the service.
    SawCorrection,
    /// The player was told of the save here that the account does not use.
    SawOther,
}

/// What a step left, and whether another save is played since.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressAnswer {
    #[serde(flatten)]
    look: account_save::Look,
    save_changed: bool,
}

/// Asks the service how the account's progress is, and does `step` with it and the save here. With no
/// clear answer or while the game runs, it fails with nothing sent nor changed. With a runtime that does
/// not keep the progress nothing is asked of the service either: at most it settles which save the
/// account plays. `shown` goes with `SawCorrection`: the sends that the window was about (`Look::taken_off`).
#[tauri::command]
async fn account_progress(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    step: ProgressStep,
    shown: Option<Vec<String>>,
) -> Result<ProgressAnswer, AlboriaError> {
    let failed = |detail: String| AlboriaError::local_error("saves", detail);
    let shown = shown.unwrap_or_default();
    let paths = settings_paths(&app).map_err(failed)?;
    let runtime = runtime_dir(&app).map_err(failed)?;
    if !save_accounts::keeps_progress(&runtime) {
        if save_accounts::supported(&runtime) {
            let saves = paths.saves_folder().map_err(failed)?;
            saves::with_game_closed(&saves, || game_running(&app, &app.state::<GameProcess>()), |_| {
                settle_without_progress(&app, &runtime, &saves).map_err(SavesError::Io)
            })?;
        }
        return Err(AlboriaError::local_error("progressUnsupported", "the runtime does not keep the account's progress"));
    }
    // Every request says for whom it is: the player may change accounts at any moment.
    let Some(account) = paths.playing_account().map_err(failed)? else {
        return Err(AlboriaError::local_error("progressChanged", "no account plays, or its id is not known"));
    };
    let (identity, gamertag) = (alboria_identity(&app)?, alboria_gamertag(&app)?);
    // With the stream of the save's sends, the answer says how far the service has them (`sends_left`).
    let played = paths.saves_folder().and_then(|saves| active_save(&app, &saves)).ok().filter(|active| active.goes_with(account));
    let route = progress::state_route(played.and_then(|active| save_accounts::stream_of(&active.folder)).as_deref());
    let answer = alboria.request_of(account, &identity, &gamertag, &route, None).await?;
    let Some(standing) = progress::standing_in(&answer) else {
        return Err(AlboriaError::local_error("progress", "the service's answer does not say how the progress is"));
    };
    let work = move || {
        // The player may have changed accounts while the service answered.
        if paths.playing_account().map_err(failed)? != Some(account) {
            return Err(AlboriaError::local_error("progressChanged", "another account plays now"));
        }
        let saves = paths.saves_folder().map_err(failed)?;
        let before = active_save(&app, &saves).map_err(failed)?;
        let know = |standing| *app.state::<KnownStanding>().0.lock().unwrap() = Some((account, standing));
        know(standing);
        let backups = save_backups(&app)?;
        let alboria = app.state::<Alboria>();
        let telling = matches!(step, ProgressStep::Told);
        let game = progress_build(&runtime);
        let look = account_save::with_told(&paths, account, telling, |told| saves::with_game_closed(&saves, || game_running(&app, &app.state::<GameProcess>()), |held| {
            let save = account_save::AccountSave {
                root: &saves,
                account,
                gamertag: &gamertag,
                told,
                game: &game,
                backups: &backups,
                read: &|save| progress::read_save(&runtime, save),
                send: &|route, body| {
                    let request = alboria.request_of(account, &identity, &gamertag, route, Some(body));
                    held.aside(|| tauri::async_runtime::block_on(request))?
                },
            };
            Ok(match step {
                ProgressStep::Look | ProgressStep::Told => save.look(&answer),
                ProgressStep::Choose => save.choose(&answer),
                ProgressStep::Join => save.join(&answer),
                ProgressStep::Keep => save.keep(&answer),
                ProgressStep::Leave => save.leave(&answer),
                ProgressStep::SawCorrection => save.saw_correction(&answer, &shown),
                ProgressStep::SawOther => save.saw_other(&answer),
                ProgressStep::Erase => save.erase(&answer, &mut app.state::<SentReset>().0.lock().unwrap()),
            })
        })?)?;
        know(look.standing);
        let save_changed = active_save(&app, &saves).map_err(failed)? != before;
        Ok(ProgressAnswer { look, save_changed })
    };
    // It reads files, runs the runtime and waits for the service: off the threads of the others.
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| AlboriaError::local_error("saves", error.to_string()))?
}

/// The reset of the account's progress that has no answer yet.
#[derive(Default)]
struct SentReset(std::sync::Mutex<progress::PendingReset>);

/// Whether the game runs, started by this launcher or by an earlier run of it.
fn game_running(app: &tauri::AppHandle, process: &GameProcess) -> bool {
    process.is_running()
        || matches!((runtime_dir(app), cache_dir(app)), (Ok(runtime), Ok(cache)) if prepare::game_running(&runtime, &cache))
}

// --- The preparation of the shaders (prepare.rs) ------------------------------------------------

impl prepare::Host for tauri::AppHandle {
    fn show(&self, view: &prepare::View) {
        let _ = self.emit(prepare::EVENT, view);
    }

    fn job(&self) -> Option<prepare::Job> {
        let runtime = runtime_dir(self).ok()?;
        if !prepare::supported(&runtime) || BUILDING.load(Ordering::SeqCst) || !runtime_current(self) {
            return None;
        }
        let paths = settings_paths(self).ok()?;
        let settings = paths.load().ok()?;
        if !settings.prepare_shaders || game_running(self, &self.state::<GameProcess>()) {
            return None;
        }
        let game = std::path::PathBuf::from(settings.game_folder?);
        let (saves, cache) = (paths.saves_folder().ok()?, cache_dir(self).ok()?);
        let folders = LaunchFolders { runtime: &runtime, game: Some(&game), saves: &saves, cache: &cache };
        // What Play passes of where things are and what is drawn with; nothing of the account, the
        // network or the sound. macOS has one graphics card.
        let gpu = gpus::LaunchChoice { device_uuid: None, prime_offload: false, chosen_missing: false };
        let arguments = match runtime::launch_arguments(&folders, &gpu) {
            Ok(arguments) => arguments,
            Err(error) => {
                log::warn!("shaders: not prepared, the game could not start either: {error:?}");
                return None;
            }
        };
        let failures = self.path().app_data_dir().ok()?.join("prepare-failures.json");
        Some(prepare::Job { runtime, cache, failures, arguments })
    }
}

/// Keeps the preparation of the shaders away while something changes what it reads, or needs the
/// graphics card or the runtime for itself; it looks again when the last of these ends.
fn without_preparation(app: &tauri::AppHandle) -> prepare::Hold<tauri::AppHandle> {
    app.state::<prepare::Preparation>().hold(app)
}

/// Looks again at whether there is something to prepare.
pub(crate) fn look_at_preparation(app: &tauri::AppHandle) {
    app.state::<prepare::Preparation>().look(app);
}

/// The interface is there to show it: looks at whether there is something to prepare, and returns
/// what is shown until then.
#[tauri::command]
async fn prepare_open(app: tauri::AppHandle, preparation: tauri::State<'_, prepare::Preparation>) -> Result<prepare::View, String> {
    preparation.look(&app);
    Ok(preparation.view())
}

/// Whether the installed runtime can prepare the shaders, which is when the setting is offered.
#[tauri::command]
fn prepare_supported(app: tauri::AppHandle) -> bool {
    runtime_dir(&app).is_ok_and(|runtime| prepare::supported(&runtime))
}

#[tauri::command]
fn prepare_pause(app: tauri::AppHandle, preparation: tauri::State<'_, prepare::Preparation>) {
    preparation.pause(&app);
}

#[tauri::command]
fn prepare_resume(preparation: tauri::State<'_, prepare::Preparation>) {
    preparation.resume();
}

/// `async`: it may make the content's patch first.
#[tauri::command]
async fn prepare_retry(app: tauri::AppHandle, preparation: tauri::State<'_, prepare::Preparation>) -> Result<(), String> {
    preparation.retry(&app);
    Ok(())
}

/// Returns the current state of saved games.
#[tauri::command]
async fn get_save_status(app: tauri::AppHandle, process: tauri::State<'_, GameProcess>) -> Result<SaveStatus, String> {
    let saves = settings_paths(&app)?.saves_folder()?;
    let backups = save_backups(&app).map_err(|e| format!("{e:?}"))?;
    // A replacement that was cut ends here, before its save is shown; not while a game or another
    // launcher uses the saves.
    let held = saves::hold(&saves).ok();
    if held.is_some() && !game_running(&app, &process) {
        save_accounts::recover_all(&saves).map_err(|e| e.to_string())?;
    }
    let active = active_save(&app, &saves)?;
    let whose = if runtime_dir(&app).is_ok_and(|runtime| save_accounts::supported(&runtime)) {
        Whose { keeps_progress: keeps_progress(&app), ..whose_saves(&saves, &active).map_err(|e| e.to_string())? }
    } else {
        Whose::default()
    };
    Ok(saves::inspect_saves(&backups, &Place::from(&active), whose))
}

/// Whose the saves of `root` are, seen from the one that is played.
fn whose_saves(root: &Path, active: &save_accounts::Active) -> std::io::Result<Whose> {
    use save_accounts::Owner;
    let own = |owner: Owner| match owner {
        Owner::Account { id, .. } => active.player == Some(id),
        _ => false,
    };
    let saves = save_accounts::saves_in(root)?;
    Ok(Whose {
        per_account: true,
        keeps_progress: false,
        own_save: own(active.owner),
        in_account: own(active.owner) && matches!(active.owner, Owner::Account { confirmed: true, .. }),
        other_accounts: saves.iter().any(|save| matches!(save.owner, Owner::Account { .. }) && !own(save.owner)),
        unknown_owner: account_save::some_unknown(root)?,
    })
}

/// Whether files of the save that is about to be played (`other_save`: the one that nobody owns) are
/// missing, as the runtime reads it: the player is told before the game opens. `false` when that cannot be
/// known, or the runtime has one save for everybody. `async`: it runs the runtime, which takes a moment.
#[tauri::command]
async fn save_files_missing(app: tauri::AppHandle, process: tauri::State<'_, GameProcess>, other_save: Option<bool>) -> Result<bool, SavesError> {
    let runtime = runtime_dir(&app).map_err(SavesError::Io)?;
    if !save_accounts::supported(&runtime) {
        return Ok(false);
    }
    let saves = settings_paths(&app).and_then(|paths| paths.saves_folder()).map_err(SavesError::Io)?;
    saves::with_game_closed(&saves, || game_running(&app, &process), |_| {
        let other = if other_save.unwrap_or(false) { save_accounts::nobodys(&saves)? } else { None };
        let folder = match other {
            Some(other) => other.folder,
            None => active_save(&app, &saves).map_err(SavesError::Io)?.folder,
        };
        let read = folder.is_dir().then(|| progress::read_save(&runtime, &folder)).transpose().map_err(SavesError::Io)?;
        Ok(read.and_then(|read| read.trouble()) == Some(progress::Trouble::Lost))
    })
}

/// Runs `work` on the save that is played and the launcher's backups, with the game closed.
fn with_saves<T>(
    app: &tauri::AppHandle,
    process: &GameProcess,
    work: impl FnOnce(&save_backups::Store, &Place) -> Result<T, SavesError>,
) -> Result<T, SavesError> {
    let saves = settings_paths(app).and_then(|paths| paths.saves_folder()).map_err(SavesError::Io)?;
    let backups = save_backups(app)?;
    saves::with_game_closed(&saves, || game_running(app, process), |_| {
        let active = active_save(app, &saves).map_err(SavesError::Io)?;
        // A new save says whose it is before anything is put in it.
        save_accounts::ensure(&active)?;
        work(&backups, &Place::from(&active))
    })
}

/// Removes orphaned checkpoint headers, after backing up the saves; returns how many it removed.
/// Errors are `{"kind": "...", "detail": "..."}` (`SavesError`), worded by the interface. Like the
/// three commands below, it is refused with `gameRunning` while the game runs.
#[tauri::command]
async fn repair_saves(app: tauri::AppHandle, process: tauri::State<'_, GameProcess>) -> Result<usize, SavesError> {
    with_saves(&app, &process, saves::repair_saves)
}

/// Erases the player's save, backing it up first.
#[tauri::command]
async fn reset_saves(app: tauri::AppHandle, process: tauri::State<'_, GameProcess>) -> Result<(), SavesError> {
    with_saves(&app, &process, |backups, save| backups.reset(save))
}

/// Creates a backup of the current save, at the player's request (keeping the newest
/// `save_backups::MAX_BACKUPS`); `None` when there is nothing to copy.
#[tauri::command]
async fn create_save_backup(
    app: tauri::AppHandle,
    process: tauri::State<'_, GameProcess>,
) -> Result<Option<BackupInfo>, SavesError> {
    with_saves(&app, &process, |backups, save| backups.create(save, save_backups::BackupKind::Manual))
}

/// Restores a chosen backup, backing up what it replaces first.
#[tauri::command]
async fn restore_save_backup(
    app: tauri::AppHandle,
    process: tauri::State<'_, GameProcess>,
    backup_id: String,
) -> Result<(), SavesError> {
    with_saves(&app, &process, |backups, save| backups.restore(save, &backup_id))
}

/// Opens the save games folder in the system file manager.
#[tauri::command]
async fn open_saves_folder(app: tauri::AppHandle) -> Result<(), String> {
    let saves = settings_paths(&app)?.saves_folder()?;
    let active = active_save(&app, &saves)?;
    if !active.folder.exists() {
        let _held = saves::hold(&saves).map_err(|e| format!("{e:?}"))?;
        save_accounts::ensure(&active).map_err(|e| e.to_string())?;
    }
    saves::open_saves_folder_internal(&active.folder)
}

/// Shows the saves folder itself in Finder (selected in the folder that holds it), since the
/// default one is inside Library, which Finder hides.
#[tauri::command]
async fn reveal_saves_folder(app: tauri::AppHandle) -> Result<(), String> {
    let saves = settings_paths(&app)?.saves_folder()?;
    std::fs::create_dir_all(&saves).map_err(|e| e.to_string())?;
    reveal(&saves)
}

/// Opens the file picker for a downloadable content package. Returns `None` when the user cancels.
#[tauri::command]
async fn pick_dlc_package(app: tauri::AppHandle) -> Option<String> {
    let picked = app.dialog().file().blocking_pick_file()?;
    Some(picked.into_path().ok()?.to_string_lossy().into_owned())
}

/// Opens the folder picker for a new saves folder. Returns `None` when the user cancels; nothing
/// moves until `change_saves_folder`.
#[tauri::command]
async fn pick_saves_folder(app: tauri::AppHandle) -> Option<String> {
    let picked = app.dialog().file().blocking_pick_folder()?;
    Some(picked.into_path().ok()?.to_string_lossy().into_owned())
}

/// Moves the saves to `folder` and makes it the saves folder. With saves already in `folder` it
/// fails with `destinationHasSaves` unless `replace` is set (the interface asks first).
#[tauri::command]
async fn change_saves_folder(
    app: tauri::AppHandle,
    process: tauri::State<'_, GameProcess>,
    folder: String,
    replace: bool,
) -> Result<String, SavesError> {
    let paths = settings_paths(&app).map_err(SavesError::Io)?;
    let current = paths.saves_folder().map_err(SavesError::Io)?;
    let backups = save_backups(&app)?;
    let target = std::path::PathBuf::from(&folder);
    // The installed packs, which it reads, move with the saves.
    let _apart = without_preparation(&app);
    saves::with_game_closed(&current, || game_running(&app, &process), |_| {
        // The folder they go to may be another launcher's.
        let _target = if saves::same_folder(&current, &target) { None } else { saves::lock_for_launcher(&target)? };
        // Saves still in the runtime's old folder count as the current ones.
        let source = if saves::has_saves(&current) { current.clone() } else { saves::legacy_folder() };
        // Backups first (the saves that leave, and those a replace overwrites): no backup, no move.
        save_accounts::none_in_use(&source)?;
        save_accounts::none_in_use(&target)?;
        saves::backups_before_move(&backups, &source, &target, replace)?;
        saves::move_saves(&source, &target, replace)?;
        std::fs::create_dir_all(&target).map_err(|e| SavesError::Io(e.to_string()))?;
        paths.set_saves_folder(&target).map_err(SavesError::Io)
    })?;
    Ok(folder)
}

/// Loads the launcher and runtime settings (see `settings.rs`).
#[tauri::command]
async fn load_settings(app: tauri::AppHandle) -> Result<Settings, String> {
    settings_paths(&app)?.load()
}

/// Saves the launcher and runtime settings, keeping whatever else `azura.toml` holds.
#[tauri::command]
async fn save_settings(app: tauri::AppHandle, settings: Settings) -> Result<(), String> {
    let paths = settings_paths(&app)?;
    let before = paths.load().ok();
    // Asked of what is saved, since the interface leaves some of it out. Most changes (a name, a
    // language) are none of the worker's.
    let matters = |s: &Settings| (s.prepare_shaders, s.game_folder.clone(), s.graphics.clone());
    paths.save(&settings)?;
    if before.as_ref().map(matters) != paths.load().ok().as_ref().map(matters) {
        look_at_preparation(&app);
    }
    Ok(())
}

/// The installation's identity in the saves folder (see `alboria.rs`), made when the game has not
/// made it yet.
fn alboria_identity(app: &tauri::AppHandle) -> Result<Identity, AlboriaError> {
    let folder = settings_paths(app)
        .and_then(|paths| paths.saves_folder())
        .map_err(|e| AlboriaError::local_error("identity", e))?;
    alboria::load_or_create_identity(&folder).map_err(|e| AlboriaError::local_error("identity", e))
}

/// The gamertag the launcher keeps (`user_name`), which the account follows when it signs in.
fn alboria_gamertag(app: &tauri::AppHandle) -> Result<String, AlboriaError> {
    let settings = settings_paths(app)
        .and_then(|paths| paths.load())
        .map_err(|e| AlboriaError::local_error("settings", e))?;
    Ok(settings.user_name.map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).unwrap_or_else(|| "User".into()))
}

/// Signs this installation in to its Alboria account with `gamertag`, which the account takes on.
/// `no_account` (403) while no account has linked it.
#[tauri::command]
async fn alboria_sign_in(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    gamertag: String,
) -> Result<Session, AlboriaError> {
    let identity = alboria_identity(&app)?;
    let session = alboria.sign_in(&identity, gamertag.trim()).await?;
    // The account is the one this installation was linked to: a service that does not name it changes
    // nothing.
    if session.account_id.is_some() {
        remember_account(&app, session.account_id);
    }
    remember_tester(&app, session.tester);
    Ok(session)
}

/// Keeps the account's id in `launcher.toml`, which says whose save is played, also offline. A failure
/// leaves the one there was until the next sign-in.
fn remember_account(app: &tauri::AppHandle, id: Option<u64>) {
    if let Err(error) = settings_paths(app).and_then(|paths| paths.set_account_id(id)) {
        log::warn!("Whose account this is could not be saved: {error}");
    }
}

/// Keeps the account's tester flag in `launcher.toml`, where the update check reads it
/// (`SettingsPaths::testing_channel`). A failure only costs the testing channel until the next
/// sign-in, so it is logged and the request still succeeds.
fn remember_tester(app: &tauri::AppHandle, tester: bool) {
    if let Err(error) = settings_paths(app).and_then(|paths| paths.set_tester(tester)) {
        log::warn!("The account's tester flag could not be saved: {error}");
    }
}

/// Asks for a code sent to `email`: to create an account with `gamertag` ("create") or to link this
/// installation to the account of the email ("signin"). `language` is the interface's.
#[tauri::command]
async fn alboria_request_code(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    purpose: String,
    email: String,
    gamertag: Option<String>,
    language: String,
) -> Result<CodeSent, AlboriaError> {
    let identity = alboria_identity(&app)?;
    alboria.request_code(&identity, &purpose, &email, gamertag.as_deref().map(str::trim), &language).await
}

/// Uses the code: creates the account with `gamertag` or links this installation to it, and signs
/// in. No code (`None`) while the service sends none: the account is created unverified.
#[tauri::command]
async fn alboria_verify(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    purpose: String,
    email: String,
    code: Option<String>,
    gamertag: Option<String>,
    language: Option<String>,
) -> Result<Session, AlboriaError> {
    let identity = alboria_identity(&app)?;
    let code = code.as_deref().map(str::trim);
    let gamertag = gamertag.as_deref().map(str::trim);
    let session = alboria.verify(&identity, &purpose, &email, code, gamertag, language.as_deref().unwrap_or("en")).await?;
    remember_account(&app, session.account_id);
    remember_tester(&app, session.tester);
    Ok(session)
}

/// How the service is (alboria.rs, Status): whether it sends codes now, maintenance, notices and
/// warnings, with the game `title_id`'s own state when given.
#[tauri::command]
async fn alboria_status(alboria: tauri::State<'_, Alboria>, title_id: Option<String>) -> Result<alboria::Status, AlboriaError> {
    alboria.status(title_id.as_deref()).await
}

/// Asks for a code to verify the email of an account made while the service sent no codes.
#[tauri::command]
async fn alboria_verify_email_code(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    language: String,
) -> Result<CodeSent, AlboriaError> {
    let body = serde_json::json!({ "language": language });
    let answer = alboria_account_request(&app, &alboria, "/v1/account/verify-email/code", body).await?;
    Ok(alboria::code_sent_from(&answer))
}

/// Verifies the account's email with `code`.
#[tauri::command]
async fn alboria_verify_email(app: tauri::AppHandle, alboria: tauri::State<'_, Alboria>, code: String) -> Result<bool, AlboriaError> {
    alboria_account_request(&app, &alboria, "/v1/account/verify-email", serde_json::json!({ "code": code.trim() })).await?;
    Ok(true)
}

/// A request of the signed-in account, signing in first when needed.
async fn alboria_account_request(
    app: &tauri::AppHandle,
    alboria: &Alboria,
    path: &str,
    body: serde_json::Value,
) -> Result<serde_json::Value, AlboriaError> {
    let identity = alboria_identity(app)?;
    let gamertag = alboria_gamertag(app)?;
    alboria.account_request(&identity, &gamertag, path, body).await
}

/// The account as the Account screen shows it: email, gamertag, tag, devices (each with `current`
/// for this one) and, from a service that sends it, the tester flag, which is kept as well.
#[tauri::command]
async fn alboria_account(app: tauri::AppHandle, alboria: tauri::State<'_, Alboria>) -> Result<serde_json::Value, AlboriaError> {
    let account = alboria_account_request(&app, &alboria, "/v1/account", serde_json::json!({})).await?;
    if let Some(tester) = alboria::tester_in(&account) {
        remember_tester(&app, tester);
    }
    Ok(account)
}

/// Removes a device from the account; this one too, which signs this installation out of it.
#[tauri::command]
async fn alboria_remove_device(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    public_key: String,
) -> Result<(), AlboriaError> {
    let this_one = alboria_identity(&app)?.public_key().map_err(|e| AlboriaError::local_error("identity", e))? == public_key;
    alboria_account_request(&app, &alboria, "/v1/account/devices/remove", serde_json::json!({ "public_key": public_key })).await?;
    if this_one {
        alboria.forget_token();
    }
    Ok(())
}

/// Asks for a code sent to `email`, to move the account there.
#[tauri::command]
async fn alboria_email_code(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    email: String,
    language: String,
) -> Result<CodeSent, AlboriaError> {
    let body = serde_json::json!({ "email": email, "language": language });
    let answer = alboria_account_request(&app, &alboria, "/v1/account/email/code", body).await?;
    Ok(alboria::code_sent_from(&answer))
}

/// Moves the account to `email` with the code sent there.
#[tauri::command]
async fn alboria_change_email(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    email: String,
    code: String,
) -> Result<(), AlboriaError> {
    let body = serde_json::json!({ "email": email, "code": code.trim() });
    alboria_account_request(&app, &alboria, "/v1/account/email/verify", body).await.map(|_| ())
}

/// Saves everything Alboria keeps about the account in a JSON file the player picks; `false` when
/// they cancel. `async` so the picker does not freeze the window.
#[tauri::command]
async fn alboria_export(app: tauri::AppHandle, alboria: tauri::State<'_, Alboria>) -> Result<bool, AlboriaError> {
    let data = alboria_account_request(&app, &alboria, "/v1/account/export", serde_json::json!({})).await?;
    let Some(picked) = app
        .dialog()
        .file()
        .set_file_name("alboria-account.json")
        .add_filter("JSON", &["json"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = picked.into_path().map_err(|e| AlboriaError::local_error("export", e.to_string()))?;
    let text = serde_json::to_string_pretty(&data).map_err(|e| AlboriaError::local_error("export", e.to_string()))?;
    std::fs::write(&path, text).map_err(|e| AlboriaError::local_error("export", e.to_string()))?;
    Ok(true)
}

/// Which browser waits on Alboria's website with `code` (the website shows it when the player signs
/// in there "with a launcher"), and roughly from where, before the player allows it.
#[tauri::command]
async fn alboria_web_link(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    code: String,
    language: String,
) -> Result<serde_json::Value, AlboriaError> {
    alboria_account_request(&app, &alboria, "/v1/account/web-link", serde_json::json!({ "code": code, "language": language })).await
}

/// The player's answer for the browser waiting with `code`: allowed, it is signed in to this
/// account on the website; refused, the website is told so.
#[tauri::command]
async fn alboria_web_link_answer(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    code: String,
    allow: bool,
) -> Result<(), AlboriaError> {
    alboria_account_request(&app, &alboria, "/v1/account/web-link/answer", serde_json::json!({ "code": code, "allow": allow })).await?;
    Ok(())
}

/// Asks for the code that confirms deleting the account, sent to its email.
#[tauri::command]
async fn alboria_delete_code(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    language: String,
) -> Result<CodeSent, AlboriaError> {
    let answer = alboria_account_request(&app, &alboria, "/v1/account/delete/code", serde_json::json!({ "language": language })).await?;
    Ok(alboria::code_sent_from(&answer))
}

/// Deletes the account with the code (none while the service sends no codes: this device's key is
/// the proof); every device, this one too, is signed out. Its save stays on this computer with no
/// owner, and no other account takes it. That is written with the game closed.
#[tauri::command]
async fn alboria_delete(
    app: tauri::AppHandle,
    alboria: tauri::State<'_, Alboria>,
    process: tauri::State<'_, GameProcess>,
    code: Option<String>,
) -> Result<(), AlboriaError> {
    let failed = |detail: String| AlboriaError::local_error("saves", detail);
    let paths = settings_paths(&app).map_err(failed)?;
    let separate = runtime_dir(&app).is_ok_and(|runtime| save_accounts::supported(&runtime));
    let account = paths.playing_account().map_err(failed)?.filter(|_| separate);
    let saves = paths.saves_folder().map_err(failed)?;
    if account.is_some() {
        saves::with_game_closed(&saves, || game_running(&app, &process), |_| Ok(()))?;
    }
    let body = match code {
        Some(code) => serde_json::json!({ "code": code.trim() }),
        None => serde_json::json!({}),
    };
    alboria_account_request(&app, &alboria, "/v1/account/delete", body).await?;
    alboria.forget_token();
    if let Some(account) = account {
        // The account is gone already: a save that still names it is played by nobody else either.
        let left = saves::with_game_closed(&saves, || game_running(&app, &process), |_| Ok(save_accounts::leave(&saves, account)?));
        if let Err(error) = left {
            log::warn!("The save of the deleted account still names it: {error:?}");
        }
    }
    Ok(())
}

/// Alboria's website, which the launcher's Alboria buttons open.
const ALBORIA_SITE: &str = "https://alboria.org";

/// Opens Alboria's website in the system browser. The address is fixed here: the interface can open
/// nothing else.
#[tauri::command]
fn open_alboria_site(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(ALBORIA_SITE, None::<&str>).map_err(|e| e.to_string())
}

/// The languages of Alboria's website, each with its own blog at alboria.org/<language>/blog/.
const SITE_LANGUAGES: [&str; 13] = ["en", "es", "fr", "de", "it", "pt", "pl", "cs", "hu", "ru", "ja", "ko", "zh-Hant"];

/// The address of `page` of Alboria's website in `language`, or in English when the website has no such
/// language.
fn alboria_page_url(language: &str, page: &str) -> String {
    let language = SITE_LANGUAGES.iter().find(|code| **code == language).copied().unwrap_or("en");
    format!("{ALBORIA_SITE}/{language}/{page}/")
}

/// Opens Alboria's terms or privacy notice in the system browser, in the launcher's language.
#[tauri::command]
fn open_alboria_text(app: tauri::AppHandle, document: legal_texts::Document, language: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(alboria_page_url(&language, document.name()), None::<&str>).map_err(|e| e.to_string())
}

/// The terms and the privacy notice newer than the last ones this computer showed, with an account or
/// without one. The request says nothing of who asks, and it is made only with a runtime that has a save
/// for each account.
#[tauri::command]
async fn legal_changes(app: tauri::AppHandle, alboria: tauri::State<'_, Alboria>) -> Result<Vec<legal_texts::Text>, AlboriaError> {
    let failed = |detail: String| AlboriaError::local_error("settings", detail);
    if !runtime_dir(&app).is_ok_and(|runtime| save_accounts::supported(&runtime)) {
        return Ok(Vec::new());
    }
    let texts = alboria.texts().await?;
    settings_paths(&app).map_err(failed)?.changed_texts(texts).map_err(failed)
}

/// Records that the player saw `texts`.
#[tauri::command]
fn legal_seen(app: tauri::AppHandle, texts: Vec<legal_texts::Text>) -> Result<(), String> {
    settings_paths(&app)?.set_texts_shown(&texts)
}

/// Opens Alboria's blog in the system browser, in the launcher's language. Like the site, the
/// address is built here: the interface only says the language.
#[tauri::command]
fn open_alboria_blog(app: tauri::AppHandle, language: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(alboria_page_url(&language, "blog"), None::<&str>).map_err(|e| e.to_string())
}

/// Alboria's official Discord server. The website redirects this address to the server's current
/// invite, so a new invite needs no launcher release.
const ALBORIA_DISCORD: &str = "https://alboria.org/discord";

/// Opens Alboria's official Discord server in the system browser. The address is fixed here: the
/// interface can open nothing else.
#[tauri::command]
fn open_alboria_discord(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(ALBORIA_DISCORD, None::<&str>).map_err(|e| e.to_string())
}

/// Opens a link of an Alboria notice in the system's browser (or mail app). Only `https:` and
/// `mailto:` links open: a notice is written by people, and nothing else may leave the launcher.
#[tauri::command]
fn open_notice_link(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !notice_link_allowed(&url) {
        return Err(format!("not an https or mailto link: {url}"));
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Whether a notice's link may open: `https:` or `mailto:`, in any case, with something after it.
fn notice_link_allowed(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ["https://", "mailto:"].iter().any(|scheme| lower.starts_with(scheme) && lower.len() > scheme.len())
}

/// Whether there is a working C++ compiler to build the runtime with, and how to install one
/// otherwise (see `toolchain.rs`). `async`: it compiles a small test program.
#[tauri::command]
async fn get_compiler_status() -> CompilerStatus {
    toolchain::status()
}

/// Installs the compiler: opens Apple's Command Line Tools dialog on macOS (the interface then
/// checks the status until they are there), or runs the package manager on Linux and waits.
#[tauri::command]
async fn install_compiler() -> Result<(), String> {
    toolchain::install()
}

/// Describes this Mac (chip, memory), for the status lines and the "Auto" preset.
#[tauri::command]
async fn get_system_info() -> SystemInfo {
    system::system_info()
}

/// The last diagnostic file written, the only one `show_diagnostic` shows.
#[derive(Default)]
struct LastDiagnostic(std::sync::Mutex<Option<std::path::PathBuf>>);

/// What the diagnostic file is made from (see `diagnostics.rs`): the launcher's folders, the system
/// and the private values to clean out of it.
async fn diagnostic_sources(app: &tauri::AppHandle) -> Result<diagnostics::Sources, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let paths = settings_paths(app)?;
    let settings = paths.load().ok();
    let (home, users) = diagnostics::home_and_users();
    let crash_report_dirs = if cfg!(target_os = "macos") {
        let mut dirs = vec![std::path::PathBuf::from("/Library/Logs/DiagnosticReports")];
        if let Some(home) = &home {
            dirs.insert(0, home.join("Library").join("Logs").join("DiagnosticReports"));
        }
        dirs
    } else {
        Vec::new()
    };
    let runtime = runtime_dir(app)?;
    let cards = tauri::async_runtime::spawn_blocking(move || gpus::list(&runtime))
        .await
        .map_err(|e| e.to_string())?
        .map(|list| list.devices)
        .ok();
    // As launch_game decides it.
    let chosen = settings.as_ref().and_then(|settings| settings.gpu.clone());
    let nvidia_settings =
        gpus::launch_choice(chosen.as_deref(), cards.as_deref(), gpus::prime_offload_available()).prime_offload;
    let gpus = cards.unwrap_or_default().into_iter().map(|gpu| (gpu.name, gpu.kind)).collect();
    let private = diagnostics::Private {
        home,
        users,
        gamertags: settings.as_ref().and_then(|settings| settings.user_name.clone()).into_iter().collect(),
        game_folder: settings.as_ref().and_then(|settings| settings.game_folder.clone()).map(std::path::PathBuf::from),
        saves_folder: paths.saves_folder().ok(),
        hosts: diagnostics::host_names(),
    };
    let vulkan_drivers = if cfg!(target_os = "linux") {
        diagnostics::vulkan_driver_files(&diagnostics::vulkan_driver_folders(|name| std::env::var_os(name)))
    } else {
        Vec::new()
    };
    Ok(diagnostics::Sources {
        data_dir,
        kit_dir: builder::find_kit(app.path().resource_dir().ok().as_deref()),
        launcher_version: app.package_info().version.to_string(),
        system: system::system_info(),
        gpus,
        vulkan_drivers,
        nvidia_settings,
        graphics_variables: diagnostics::graphics_variables(std::env::vars_os()),
        compiler: toolchain::compiler().map(|compiler| compiler.version),
        crash_report_dirs,
        private,
    })
}

/// The files a diagnostic file would hold, for the interface to list before it is created.
#[tauri::command]
async fn diagnostic_plan(app: tauri::AppHandle) -> Result<Vec<diagnostics::PlanEntry>, String> {
    let sources = diagnostic_sources(&app).await?;
    tauri::async_runtime::spawn_blocking(move || diagnostics::plan(&sources)).await.map_err(|e| e.to_string())
}

/// Asks where to save the diagnostic file and writes it there, without the entries in `left_out`;
/// `game_output` is the game output the launcher showed. `None` when the player cancels.
#[tauri::command]
async fn create_diagnostic(
    app: tauri::AppHandle,
    left_out: Vec<String>,
    game_output: Vec<String>,
) -> Result<Option<diagnostics::Created>, diagnostics::DiagnosticError> {
    let sources = diagnostic_sources(&app).await.map_err(diagnostics::DiagnosticError::Io)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|elapsed| elapsed.as_secs()).unwrap_or(0);
    let Some(picked) = app
        .dialog()
        .file()
        .set_file_name(format!("azura-diagnostic-{now}.zip"))
        .add_filter("Zip", &["zip"])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let mut destination = picked.into_path().map_err(|e| diagnostics::DiagnosticError::Unwritable(e.to_string()))?;
    if destination.extension().is_none_or(|extension| !extension.eq_ignore_ascii_case("zip")) {
        destination.set_extension("zip");
    }
    let target = destination.clone();
    let created = tauri::async_runtime::spawn_blocking(move || diagnostics::create(&sources, &target, &left_out, &game_output))
        .await
        .map_err(|e| diagnostics::DiagnosticError::Io(e.to_string()))??;
    *app.state::<LastDiagnostic>().0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(destination);
    Ok(Some(created))
}

/// Shows the last diagnostic file written in the system's file manager.
#[tauri::command]
async fn show_diagnostic(app: tauri::AppHandle) -> Result<(), String> {
    let path = app.state::<LastDiagnostic>().0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let path = path.filter(|path| path.is_file()).ok_or("no diagnostic file written")?;
    reveal(&path)
}

/// What this launcher version brings, for the "What's new" panel (see `release_notes.rs`).
/// `None` when the changelog has no section for it.
#[tauri::command]
async fn get_release_notes(app: tauri::AppHandle) -> Option<release_notes::ReleaseNotes> {
    release_notes::current(&app.package_info().version.to_string())
}

/// Checks whether a newer launcher version is published (see `updater.rs`).
#[tauri::command]
async fn check_for_update(app: tauri::AppHandle) -> Result<Option<UpdateInfo>, String> {
    updater::check(&app).await
}

/// Installs the newer launcher version in the update window and restarts into it. Restarting
/// would leave the game without its launcher, so it waits until the game is closed.
#[tauri::command]
async fn install_update(app: tauri::AppHandle, process: tauri::State<'_, GameProcess>) -> Result<(), String> {
    if process.is_running() {
        return Err("the game is running: close it to update the launcher".into());
    }
    let _apart = without_preparation(&app);
    updater::install(app.clone()).await
}

/// The update under way, for the update window (see `updater.rs`). `None` when there is none.
#[tauri::command]
fn update_state(state: tauri::State<'_, updater::UpdateState>) -> Option<updater::PendingUpdate> {
    state.get()
}

/// What the start's update check came to (`updater::StartCheckOutcome`), once it has; the main
/// window also hears it as `update-start-check`.
#[tauri::command]
fn start_check_outcome(state: tauri::State<'_, updater::StartCheck>) -> Option<updater::StartCheckOutcome> {
    state.get()
}

/// The update that ended in this launcher after its restart (`updater::UpdateDone`), once it has;
/// the main window also hears it as `update-done`.
#[tauri::command]
fn update_done(state: tauri::State<'_, updater::UpdateDoneState>) -> Option<updater::UpdateDone> {
    state.get()
}


/// Builds and runs the Tauri application. Blocks until the last window closes.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    // Before the window opens, so nothing reads the saves folder until its saves are in place. It writes
    // the launcher's settings, so whether there were any is noted first; elsewhere, in `setup`.
    #[cfg(target_os = "macos")]
    if let Err(error) = settings::SettingsPaths::new(&saves::app_data_folder(&context.config().identifier)).note_first_start() {
        eprintln!("Whether the launcher is new here could not be noted: {error}");
    }
    #[cfg(target_os = "macos")]
    saves::move_out_of_documents_at_start(&context.config().identifier);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .manage(GameProcess::default())
        .manage(LevelImageStep::default())
        .manage(prepare::Preparation::default())
        .manage(Alboria::default())
        .manage(KnownStanding::default())
        .manage(SentReset::default())
        .manage(AlboriaEvents::default())
        .manage(LastDiagnostic::default())
        .manage(updater::UpdateState::default())
        .manage(updater::FoundUpdate::default())
        .manage(updater::StartCheck::default())
        .manage(updater::UpdateDoneState::default())
        .invoke_handler(tauri::generate_handler![
            prepare_open,
            prepare_supported,
            prepare_pause,
            prepare_resume,
            prepare_retry,
            level_images_state,
            upscale_level_images,
            cancel_level_images,
            pick_game_folder,
            pick_game_image,
            check_game_folder,
            load_settings,
            save_settings,
            get_system_info,
            get_release_notes,
            list_gpus,
            dlc_state,
            install_dlc,
            remove_dlc,
            pick_dlc_package,
            get_runtime_status,
            install_runtime,
            launch_game,
            pick_saves_folder,
            change_saves_folder,
            check_for_update,
            install_update,
            update_state,
            start_check_outcome,
            update_done,
            get_save_status,
            save_files_missing,
            account_progress,
            repair_saves,
            reset_saves,
            create_save_backup,
            restore_save_backup,
            open_saves_folder,
            reveal_saves_folder,
            get_achievements,
            get_compiler_status,
            install_compiler,
            show_build_log,
            diagnostic_plan,
            create_diagnostic,
            show_diagnostic,
            alboria_sign_in,
            alboria_request_code,
            alboria_verify,
            alboria_status,
            alboria_verify_email_code,
            alboria_verify_email,
            alboria_account,
            alboria_remove_device,
            alboria_email_code,
            alboria_change_email,
            alboria_export,
            alboria_delete_code,
            alboria_web_link,
            alboria_web_link_answer,
            alboria_delete,
            open_alboria_site,
            open_alboria_blog,
            open_alboria_text,
            legal_changes,
            legal_seen,
            open_alboria_discord,
            open_notice_link,
            join_room,
            alboria_friends,
            alboria_events_start,
            alboria_events_stop,
            alboria_server,
            alboria_server_set,
            dev_game_sound,
            dev_game_sound_set,
            dev_runtime_version,
            dev_install_version
        ])
        .setup(|app| {
            // The launcher's log: the terminal in debug builds, a file in the system's log folder in
            // release builds (macOS ~/Library/Logs/<identifier>/), kept small, with the interface's
            // own messages forwarded to it (platform.js). First, so the update's start is in it.
            let log_target = if cfg!(debug_assertions) {
                tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout)
            } else {
                tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir { file_name: Some("launcher".into()) })
            };
            #[cfg(not(target_os = "macos"))]
            if let Err(error) = settings_paths(app.handle()).and_then(|paths| paths.note_first_start()) {
                eprintln!("Whether the launcher is new here could not be noted: {error}");
            }
            app.handle().plugin(
                tauri_plugin_log::Builder::new()
                    .clear_targets()
                    .target(log_target)
                    .level(log::LevelFilter::Info)
                    .max_file_size(2_000_000)
                    .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(3))
                    .build(),
            )?;
            log::info!("Azura launcher {} starting.", app.package_info().version);
            // The development launcher talks to the Alboria server it chose (Local by default).
            if cfg!(feature = "dev") {
                let saved = dev_server_file(app.handle()).ok().and_then(|file| std::fs::read_to_string(file).ok());
                app.state::<Alboria>().set_base(dev_server_from(saved.as_deref()).url);
            }
            // Controllers navigate the interface (gamepad.rs).
            gamepad::spawn(app.handle().clone());
            // A runtime install the launcher was closed in the middle of is finished first.
            if let Ok(dir) = runtime_dir(app.handle()) {
                builder::recover(&dir);
            }
            // An update installed just before this start carries on in its own window.
            updater::resume(app.handle());
            // Otherwise the launcher first looks for a newer version, as Steam or Discord do.
            updater::open_check(app.handle());
            Ok(())
        })
        .run(context)
        .expect("error while running the Azura launcher");
}

#[cfg(test)]
mod play_answer_tests {
    use std::cell::RefCell;
    use std::fs;

    use serde_json::json;
    use tauri::async_runtime::block_on;

    use super::{PlayedSave, ask_for_play, launch_args, nobodys_save};
    use crate::save_accounts::{self, ANSWER_FILE, Active, Answer, Moment, Owner, Said, Standing};
    use crate::save_files;
    use crate::test_support::{TempFolder, example_save, files_in};

    const ANYA: u64 = 42;

    fn saves(name: &str, confirmed: bool) -> (TempFolder, Active) {
        let root = TempFolder::new(name);
        save_accounts::mark(&root, ANYA, confirmed).unwrap();
        if confirmed {
            save_accounts::confirm(&root, ANYA, Moment { started_at: 2000, revision: 1, generation: 2 }).unwrap();
        }
        save_files::write_kept(&root.join("azura-save/sends/2000/state.json"), &json!({ "format": 1, "stream": "a b" }));
        fs::write(root.join(ANSWER_FILE), "of an earlier start").unwrap();
        let active = save_accounts::active(&root, Some(ANYA), Some(Standing::Started { empty_start: false })).unwrap();
        (root, active)
    }

    #[test]
    fn play_asks_with_the_saves_stream_once_the_old_answer_is_gone() {
        for said in [Some(Said::Answer(json!({ "state": "started" }))), Some(Said::NotFound), None] {
            let (root, active) = saves("play-asks", true);
            let asked = RefCell::new(Vec::new());
            let answer = block_on(ask_for_play(true, ANYA, &active, |route: String| {
                asked.borrow_mut().push((route, root.join(ANSWER_FILE).exists()));
                std::future::ready(said.clone())
            }));
            assert_eq!(asked.into_inner(), [("/v1/azura/progress?stream=a%20b".to_owned(), false)]);
            assert_eq!(answer, said.map(|said| Answer { account: ANYA, stream: Some("a b".into()), said }));
            assert!(!root.join(ANSWER_FILE).exists());
        }
    }

    #[test]
    fn the_other_save_is_played_for_one_run_and_leaves_the_accounts_as_it_was() {
        let root = TempFolder::new("play-other");
        // With nothing of nobody's here, no new save is made for it.
        assert!(nobodys_save(&root).is_err());
        example_save(&root, "old", false);
        fs::remove_dir_all(root.join("azura-save")).unwrap();
        fs::remove_dir_all(root.join("players")).unwrap();
        let own = root.join("players/2");
        save_accounts::mark(&own, ANYA, true).unwrap();
        save_accounts::confirm(&own, ANYA, Moment { started_at: 2000, revision: 1, generation: 2 }).unwrap();
        fs::write(own.join(ANSWER_FILE), "of an earlier start").unwrap();
        let before = files_in(&own);

        let other = nobodys_save(&root).unwrap();
        assert!(!save_accounts::put_answer(&other, None).unwrap());
        assert_eq!(other.argument(), "--save_account=none");
        for offline in [false, true] {
            assert_eq!(launch_args(None, offline, PlayedSave::Nobodys).unwrap(), ["--network_mode=system_link"]);
        }
        assert!(launch_args(Some("K7QM-2XPA"), false, PlayedSave::Nobodys).is_err());
        // The account's save is as it was, and the next Play opens it.
        assert_eq!(files_in(&own), before);
        let next = save_accounts::active(&root, Some(ANYA), None).unwrap();
        assert_eq!((next.folder.as_path(), next.argument().as_str()), (own.as_path(), "--save_account=42"));
    }

    #[test]
    fn play_asks_nothing_without_a_progress_to_go_on_from() {
        let nobodys = |active: Active| Active { player: None, owner: Owner::Nobody, ..active };
        let (_first, confirmed) = saves("play-gates", true);
        let (_second, provisional) = saves("play-gates-provisional", false);
        for (what, keeps, account, active) in [
            ("a runtime without the setting", false, ANYA, confirmed.clone()),
            ("another account", true, ANYA + 1, confirmed.clone()),
            ("nobody's save", true, ANYA, nobodys(confirmed)),
            ("a save not in the account yet", true, ANYA, provisional),
        ] {
            let ask = |_: String| -> std::future::Ready<Option<Said>> { panic!("{what}: it was asked") };
            let answer = block_on(ask_for_play(keeps, account, &active, ask));
            assert_eq!(answer, None, "{what}");
        }
    }
}

#[cfg(test)]
mod notice_link_tests {
    use super::{PlayedSave::Players, alboria_page_url, launch_args, notice_link_allowed, ALBORIA_DISCORD, room_code_valid, FRIENDS_PATHS};

    #[test]
    fn the_development_launcher_mutes_the_game_unless_sound_is_on() {
        use super::dev_launch_args;
        assert_eq!(dev_launch_args("http://127.0.0.1:8080", false), ["--alboria_api_url=http://127.0.0.1:8080", "--audio_mute=true"]);
        // With sound on the mute is still sent, as false, so a mute saved in azura.toml does not win.
        assert_eq!(dev_launch_args("http://127.0.0.1:8080", true), ["--alboria_api_url=http://127.0.0.1:8080", "--audio_mute=false"]);
        // Each launcher starts with the sound off.
        assert!(!super::DEV_GAME_SOUND.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn the_development_launcher_chooses_its_server() {
        use super::{dev_server_from, server_url_valid, LOCAL_API_URL};
        assert_eq!(dev_server_from(None).url, LOCAL_API_URL);
        assert_eq!(dev_server_from(Some("local\n")).choice, "local");
        assert_eq!(dev_server_from(Some("production")).url, crate::alboria::DEFAULT_API_URL);
        let other = dev_server_from(Some("http://192.168.1.20:8080/"));
        assert_eq!((other.choice.as_str(), other.url.as_str()), ("other", "http://192.168.1.20:8080"));
        // Anything else falls back to Local.
        assert_eq!(dev_server_from(Some("ftp://x")).choice, "local");
        assert!(!server_url_valid("http://"));
        assert!(!server_url_valid("https://a b"));
    }

    #[test]
    fn only_room_codes_and_friends_paths_pass() {
        assert!(room_code_valid("K7QM-2XPA"));
        assert!(room_code_valid("K7QM2XPA"));
        assert!(!room_code_valid("K7Q"));
        assert!(!room_code_valid("K7QM 2XPA; rm"));
        assert!(!room_code_valid("--alboria_api_url=x"));
        assert!(FRIENDS_PATHS.contains(&"/v1/friends/room"));
        assert!(!FRIENDS_PATHS.contains(&"/v1/account/delete"));
    }

    #[test]
    fn an_offline_launch_plays_in_system_link() {
        assert!(launch_args(None, false, Players).unwrap().is_empty());
        assert_eq!(launch_args(None, true, Players).unwrap(), ["--network_mode=system_link"]);
        assert_eq!(launch_args(Some("K7QM-2XPA"), false, Players).unwrap(), ["--alboria_join_code=K7QM-2XPA"]);
        assert!(launch_args(Some("--network_mode=online"), false, Players).is_err());
    }

    #[test]
    fn the_game_reports_the_launchers_own_version() {
        use super::client_arg;
        if cfg!(feature = "dev") {
            assert_eq!(client_arg("0.7.5"), None);
            return;
        }
        assert_eq!(client_arg("0.7.5").as_deref(), Some("--alboria_client=azura/0.7.5"));
        assert_eq!(client_arg("0.7.5-test.2").as_deref(), Some("--alboria_client=azura/0.7.5-test.2"));
        // The version this launcher is built with.
        assert_eq!(client_arg(env!("CARGO_PKG_VERSION")), Some(format!("--alboria_client=azura/{}", env!("CARGO_PKG_VERSION"))));
    }

    #[test]
    fn only_https_and_mailto_links_open() {
        assert_eq!(alboria_page_url("es", "blog"), "https://alboria.org/es/blog/");
        assert_eq!(alboria_page_url("zh-Hant", "blog"), "https://alboria.org/zh-Hant/blog/");
        assert_eq!(alboria_page_url("../evil", "blog"), "https://alboria.org/en/blog/");
        assert_eq!(alboria_page_url("es", "privacy"), "https://alboria.org/es/privacy/");
        assert_eq!(ALBORIA_DISCORD, "https://alboria.org/discord");
        assert!(notice_link_allowed("https://alboria.org/estado"));
        assert!(notice_link_allowed("HTTPS://alboria.org"));
        assert!(notice_link_allowed("mailto:hola@alboria.org"));
        assert!(!notice_link_allowed("http://alboria.org"));
        assert!(!notice_link_allowed("javascript:alert(1)"));
        assert!(!notice_link_allowed("file:///etc/passwd"));
        assert!(!notice_link_allowed("https://"));
    }
}

#[cfg(test)]
mod level_images_refusal_tests {
    use super::{apply_kit_update_kind, builder, level_images_refusal, RuntimeStatus};

    /// A runtime built from the kit, as `runtime_status` reports it, before its update kind is set.
    fn kit_status(installed: bool) -> RuntimeStatus {
        RuntimeStatus {
            installed,
            build_found: true,
            update_available: false,
            path: String::new(),
            source: "kit",
            update_kind: None,
        }
    }

    #[test]
    fn a_current_runtime_runs_the_step() {
        let mut status = kit_status(true);
        apply_kit_update_kind(&mut status, builder::UpdateKind::None);
        assert_eq!(level_images_refusal(false, &status), None);
    }

    #[test]
    fn a_runtime_build_under_way_holds_the_step() {
        // Even over a runtime that reads as current: the build replaces it.
        let reason = level_images_refusal(true, &kit_status(true)).unwrap();
        assert!(reason.contains("build is under way"), "{reason}");
    }

    #[test]
    fn a_runtime_older_than_the_kit_holds_the_step() {
        // After a launcher update, until the Game step has built or relinked it.
        for kind in [builder::UpdateKind::Build, builder::UpdateKind::Link] {
            let mut status = kit_status(true);
            apply_kit_update_kind(&mut status, kind);
            let reason = level_images_refusal(false, &status).unwrap();
            assert!(reason.contains("older than the launcher's"), "{kind:?}: {reason}");
        }
    }

    #[test]
    fn a_missing_runtime_holds_the_step() {
        let reason = level_images_refusal(false, &kit_status(false)).unwrap();
        assert!(reason.contains("not installed"), "{reason}");
    }

    #[test]
    fn a_newer_project_build_holds_the_step() {
        let status = RuntimeStatus { source: "build", update_available: true, ..kit_status(true) };
        assert!(level_images_refusal(false, &status).is_some());
    }
}

#[cfg(test)]
mod update_preparation_tests {
    use super::{apply_kit_update_kind, builder, preparation_after_update, RuntimeStatus};

    /// A runtime built from the kit, installed, as `runtime_status` reports it before the kit is read.
    fn kit_status(installed: bool) -> RuntimeStatus {
        RuntimeStatus {
            installed,
            build_found: true,
            update_available: false,
            path: String::new(),
            source: "kit",
            update_kind: None,
        }
    }

    fn keys(build: &str, link: &str) -> builder::KitKeys {
        builder::KitKeys { build: build.into(), link: link.into() }
    }

    /// The record of a runtime built from a kit with `built` keys, for game "xex" with compiler "cc".
    fn built_with(built: builder::KitKeys) -> builder::BuildState {
        builder::BuildState {
            kit_revision: "old".into(),
            keys: Some(built),
            xex_sha256: "xex".into(),
            compiler: "cc".into(),
            objects: vec!["obj/a.o".into()],
        }
    }

    /// The status after a launcher update brought the kit `new`, over a runtime built as `state`.
    fn after_update(state: Option<&builder::BuildState>, new: &builder::KitKeys) -> RuntimeStatus {
        let installed = state.is_some();
        let mut status = kit_status(installed);
        apply_kit_update_kind(&mut status, builder::update_kind(state, new, "xex", "cc", installed, installed));
        status
    }

    #[test]
    fn a_new_kit_whose_generated_code_changed_rebuilds_the_runtime() {
        let state = built_with(keys("b1", "l1"));
        let status = after_update(Some(&state), &keys("b2", "l2"));
        assert_eq!(preparation_after_update(&status, || true), Some("build"));
    }

    #[test]
    fn a_new_kit_that_only_changed_the_link_relinks_the_runtime() {
        let state = built_with(keys("b1", "l1"));
        let status = after_update(Some(&state), &keys("b1", "l2"));
        assert_eq!(preparation_after_update(&status, || true), Some("link"));
    }

    #[test]
    fn a_runtime_never_built_is_built_after_the_update() {
        let status = after_update(None, &keys("b1", "l1"));
        assert_eq!(preparation_after_update(&status, || true), Some("build"));
    }

    #[test]
    fn a_runtime_already_built_from_the_new_kit_is_left_alone() {
        let state = built_with(keys("b1", "l1"));
        let status = after_update(Some(&state), &keys("b1", "l1"));
        let mut asked = false;
        assert_eq!(preparation_after_update(&status, || { asked = true; true }), None);
        // The game folder is only checked when there is something to build.
        assert!(!asked);
    }

    #[test]
    fn a_stale_runtime_without_a_known_game_waits_for_play() {
        let state = built_with(keys("b1", "l1"));
        let status = after_update(Some(&state), &keys("b2", "l2"));
        assert_eq!(preparation_after_update(&status, || false), None);
    }

    #[test]
    fn a_runtime_not_built_from_the_kit_is_left_alone() {
        for source in ["build", "none"] {
            let status = RuntimeStatus { source, update_available: true, ..kit_status(false) };
            assert_eq!(preparation_after_update(&status, || true), None, "source {source}");
        }
    }

    #[test]
    fn a_missing_runtime_without_a_kind_is_a_first_build() {
        let status = kit_status(false);
        assert_eq!(preparation_after_update(&status, || true), Some("first build"));
        let status = RuntimeStatus { update_available: true, ..kit_status(true) };
        assert_eq!(preparation_after_update(&status, || true), Some("update"));
    }
}
