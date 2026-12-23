//! Where the game keeps its saves, and moving them when the player picks another folder.
//!
//! The runtime stores everything it writes for the player (campaign checkpoints, player storage,
//! profiles) under its user data folder (`user_data_root`), laid out as on the console:
//! `<XUID>/<title ID>/...` for saved content and `<title ID>/profile/...` for profiles. The
//! launcher chooses that folder and passes it to the runtime on start-up.
//!
//! Before the launcher managed it, the runtime used `~/.local/share/azura`. Its saves are moved to
//! the chosen folder the first time the game starts from the launcher. The shader cache that
//! folder also holds is not a save: it goes to the launcher's own cache folder instead.
//!
//! On macOS the default saves folder is `Saves` in the launcher's data folder, out of Documents
//! (which macOS guards with an access prompt). Saves still in the Documents folder Linux and
//! Windows use by default are moved there once, when the launcher starts
//! (`move_out_of_documents`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::save_backups::{BackupInfo, BackupKind, Store};
use crate::save_files;

/// Folder for saves when the player has not chosen one on Linux and Windows, relative to the home
/// folder; on macOS, the folder `move_out_of_documents` moves saves out of. The development
/// launcher has its own, so it never touches the published launcher's saves or its Alboria
/// identity (which lives in the saves folder).
const DOCUMENTS_SAVES: &str = if cfg!(feature = "dev") {
    "Documents/Games Saves/Gears3-Azura (DEV)"
} else {
    "Documents/Games Saves/Gears3-Azura"
};

/// Folder for saves when the player has not chosen one on macOS, inside the launcher's data
/// folder. The development launcher has its own data folder (its own bundle identifier), so its
/// saves stay apart from the published launcher's.
const APP_DATA_SAVES: &str = "Saves";

/// Where the runtime kept its data before the launcher chose the folder, relative to home.
const LEGACY_USER_DATA: &str = ".local/share/azura";

/// Entry of the runtime's user data folder that is a cache, not a save.
const CACHE_ENTRY: &str = "cache";

/// Why saves could not be moved. Serialized as `{"kind": "...", "detail": "..."}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum SavesError {
    /// The destination already holds saves; moving needs the player's permission to replace them.
    DestinationHasSaves(String),
    /// The destination is inside the folder being moved (or the other way round).
    NestedFolders,
    /// The backup asked for does not exist.
    BackupMissing(String),
    /// The backup asked for is not whole, so nothing was restored.
    BackupDamaged(String),
    /// The saves could not be copied, so nothing was changed.
    BackupFailed(String),
    /// The game is running, and its saves must not change under it.
    GameRunning(String),
    /// A file operation failed.
    Io(String),
}

impl From<io::Error> for SavesError {
    fn from(error: io::Error) -> Self {
        SavesError::Io(error.to_string())
    }
}

/// The user's home folder: `HOME`, or `USERPROFILE` on Windows, which has no `HOME`.
fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Folder saves go to when the player has not chosen one: in the launcher's data folder
/// (`app_data`) on macOS, in Documents on Linux and Windows.
pub fn default_folder(app_data: &Path) -> PathBuf {
    default_folder_for(app_data, cfg!(target_os = "macos"))
}

/// `default_folder` for macOS (`macos`) or for the other systems, so tests check both anywhere.
fn default_folder_for(app_data: &Path, macos: bool) -> PathBuf {
    if macos {
        app_data.join(APP_DATA_SAVES)
    } else {
        documents_folder()
    }
}

/// The default saves folder in Documents: the default on Linux and Windows, and on macOS the
/// folder `move_out_of_documents` moves saves out of.
pub fn documents_folder() -> PathBuf {
    home().join(DOCUMENTS_SAVES)
}

/// Where the runtime kept its data before the launcher managed it.
pub fn legacy_folder() -> PathBuf {
    home().join(LEGACY_USER_DATA)
}

/// Entries of a user data folder that are saves (everything except the cache and hidden files).
fn save_entries(folder: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(folder) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name != CACHE_ENTRY && !name.starts_with('.')
        })
        .map(|entry| entry.path())
        .collect()
}

/// Whether `folder` holds any saves.
pub fn has_saves(folder: &Path) -> bool {
    !save_entries(folder).is_empty()
}

/// Moves `from` to `to`, also across disks (where a rename is not possible) by copying and then
/// removing the original.
fn move_entry(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_entry(from, to)?;
    if fs::symlink_metadata(from)?.is_dir() {
        fs::remove_dir_all(from)
    } else {
        fs::remove_file(from)
    }
}

fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_entry(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

fn remove_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    }
}

/// `path` with links resolved, also when it does not exist yet: its nearest existing ancestor is
/// resolved and the rest appended (on macOS `/tmp` is a link to `/private/tmp`, so comparing an
/// unresolved path with a resolved one would miss that one folder is inside the other).
fn canonical(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if let Ok(resolved) = fs::canonicalize(&current) {
            return missing.iter().rev().fold(resolved, |acc, part| acc.join(part));
        }
        match (current.file_name().map(|n| n.to_os_string()), current.parent()) {
            (Some(name), Some(parent)) => {
                missing.push(name);
                current = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Moves the saves of `from` into `to`. When `to` already holds saves it stops with
/// `DestinationHasSaves` unless `replace` is set, in which case entries with the same name in `to`
/// are replaced. Moving a folder into itself does nothing.
pub fn move_saves(from: &Path, to: &Path, replace: bool) -> Result<usize, SavesError> {
    let (from_c, to_c) = (canonical(from), canonical(to));
    if from_c == to_c {
        return Ok(0);
    }
    if to_c.starts_with(&from_c) || from_c.starts_with(&to_c) {
        return Err(SavesError::NestedFolders);
    }
    let entries = save_entries(from);
    if entries.is_empty() {
        return Ok(0);
    }
    if has_saves(to) && !replace {
        return Err(SavesError::DestinationHasSaves(to.to_string_lossy().into_owned()));
    }
    fs::create_dir_all(to).map_err(|e| SavesError::Io(format!("{}: {e}", to.display())))?;
    for entry in &entries {
        let target = to.join(entry.file_name().unwrap_or_default());
        remove_entry(&target).map_err(|e| SavesError::Io(format!("{}: {e}", target.display())))?;
        move_entry(entry, &target).map_err(|e| SavesError::Io(format!("{}: {e}", entry.display())))?;
    }
    Ok(entries.len())
}

/// Backs up the saves a move from `from` to `to` would touch, before it touches them: those in
/// `from` always, and those already in `to` when `replace` lets the move overwrite them. A move
/// that would do nothing or that `move_saves` refuses (same or nested folders, nothing to move, a
/// destination with saves and no `replace`) makes no backup. A backup that fails stops the move.
pub fn backups_before_move(backups: &Store, from: &Path, to: &Path, replace: bool) -> Result<Vec<BackupInfo>, SavesError> {
    let (from_c, to_c) = (canonical(from), canonical(to));
    let refused = from_c == to_c || to_c.starts_with(&from_c) || from_c.starts_with(&to_c);
    if refused || !has_saves(from) || (has_saves(to) && !replace) {
        return Ok(Vec::new());
    }
    let mut made = backups.create(from, BackupKind::BeforeMove)?.into_iter().collect::<Vec<_>>();
    if has_saves(to) {
        made.extend(backups.create(to, BackupKind::BeforeReplace)?);
    }
    Ok(made)
}

/// Gets `saves` ready before the game starts: creates it and, the first time, brings over the
/// saves the runtime wrote to its old folder and moves that folder's shader cache to `cache`.
/// Nothing is replaced: when both folders hold saves, the old ones stay where they are.
pub fn prepare(saves: &Path, cache: &Path) -> Result<(), SavesError> {
    let legacy = legacy_folder();
    // The runtime's old folder belongs to the published launcher: the development one leaves it.
    if !cfg!(feature = "dev") && has_saves(&legacy) && !has_saves(saves) {
        move_saves(&legacy, saves, false)?;
    }
    let legacy_cache = legacy.join(CACHE_ENTRY);
    if legacy_cache.is_dir() && !cache.exists() {
        if let Some(parent) = cache.parent() {
            fs::create_dir_all(parent).map_err(|e| SavesError::Io(e.to_string()))?;
        }
        move_entry(&legacy_cache, cache).map_err(|e| SavesError::Io(e.to_string()))?;
    }
    fs::create_dir_all(saves).map_err(|e| SavesError::Io(format!("{}: {e}", saves.display())))?;
    fs::create_dir_all(cache).map_err(|e| SavesError::Io(format!("{}: {e}", cache.display())))
}

/// What `move_out_of_documents` did with the saves in Documents. The move runs only on macOS; on
/// the other systems this code is built for its tests alone.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentsMove {
    /// Nothing to move: done on an earlier start, a folder the player chose, or no saves there.
    NotNeeded,
    /// The saves are now in the default folder.
    Moved,
    /// The game was running, so the saves stay in Documents, which becomes the saves folder.
    KeptGameRunning,
    /// Moving failed (the reason is attached) and nothing changed: the saves stay in Documents,
    /// which becomes the saves folder.
    KeptFailed(String),
}

/// Moves, once, the saves of a player who never chose a folder from Documents (`documents`) to
/// the default folder (`default`), and records that it ran so it never runs again.
///
/// It runs when the launcher starts, before anything reads the saves folder: an empty default
/// would otherwise look like a new player, and the account would make a new `identity.toml`
/// there. A folder the player chose is never moved. The saves leaving are backed up first
/// ("Before moving", as when the player moves them from the Saves page), and `identity.toml`
/// moves with them but stays out of the backup, so its key is never copied.
///
/// The whole folder moves in one rename, or is copied and then removed when it is on another
/// disk, so a failure leaves it complete in Documents, never split between the two. When the game
/// is running (`game_running`) or the move fails, Documents is recorded as the chosen saves
/// folder: everything keeps working from there, and the Saves page offers the move.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn move_out_of_documents(
    settings: &crate::settings::SettingsPaths,
    documents: &Path,
    default: &Path,
    backups: &Store,
    game_running: impl FnOnce() -> bool,
) -> DocumentsMove {
    match settings.documents_move_done() {
        Ok(false) => {}
        // Already done, or the settings cannot be read: nothing is moved on a guess.
        Ok(true) | Err(_) => return DocumentsMove::NotNeeded,
    }
    let chosen = settings.chosen_saves_folder().ok().flatten();
    if chosen.is_some() || !has_saves(documents) {
        // A folder left with nothing in it but hidden files goes; anything else stays.
        if chosen.is_none() {
            remove_empty_folder(documents);
        }
        return record(settings, None, DocumentsMove::NotNeeded);
    }
    if game_running() {
        return record(settings, Some(documents), DocumentsMove::KeptGameRunning);
    }
    let moved = if has_saves(default) {
        Err(SavesError::DestinationHasSaves(default.to_string_lossy().into_owned()))
    } else {
        backups_before_move(backups, documents, default, false).and_then(|_| relocate_folder(documents, default))
    };
    match moved {
        Ok(()) => {
            // "Games Saves" may hold other games' saves: it goes only when nothing is left in it.
            if let Some(parent) = documents.parent() {
                let _ = fs::remove_dir(parent);
            }
            record(settings, None, DocumentsMove::Moved)
        }
        Err(error) => record(settings, Some(documents), DocumentsMove::KeptFailed(format!("{error:?}"))),
    }
}

/// Runs `move_out_of_documents` for the launcher with bundle `identifier`, whose data folder is
/// `~/Library/Application Support/<identifier>` (Tauri's `app_data_dir` on macOS), and logs what
/// it did. Called when the launcher starts, before its window opens.
#[cfg(target_os = "macos")]
pub fn move_out_of_documents_at_start(identifier: &str) {
    let app_data = home().join("Library/Application Support").join(identifier);
    let settings = crate::settings::SettingsPaths::new(&app_data);
    let executable = crate::runtime::executable_path(&app_data.join("runtime"));
    let outcome = move_out_of_documents(
        &settings,
        &documents_folder(),
        &settings.default_saves_folder(),
        &Store::new(&app_data),
        || runtime_running(&executable),
    );
    match outcome {
        DocumentsMove::NotNeeded => {}
        DocumentsMove::Moved => log::info!("Moved the saves out of Documents to {}", settings.default_saves_folder().display()),
        DocumentsMove::KeptGameRunning => log::warn!("The game is running: the saves stay in Documents"),
        DocumentsMove::KeptFailed(error) => log::warn!("Moving the saves out of Documents failed, they stay there: {error}"),
    }
}

/// Records that `move_out_of_documents` ran (with `kept` as the chosen saves folder when the saves
/// stayed there) and returns `outcome`. A failure to record is logged: the next start tries again.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn record(settings: &crate::settings::SettingsPaths, kept: Option<&Path>, outcome: DocumentsMove) -> DocumentsMove {
    if let Err(error) = settings.record_documents_move(kept) {
        log::warn!("Could not record the move of the saves out of Documents: {error}");
    }
    outcome
}

/// Moves the folder `from` to `to` (which holds no saves): one rename on the same disk, else a
/// copy followed by removing `from`. A copy that fails is removed, leaving `from` as it was.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn relocate_folder(from: &Path, to: &Path) -> Result<(), SavesError> {
    let io = |path: &Path, error: io::Error| SavesError::Io(format!("{}: {error}", path.display()));
    // Only hidden files (or nothing) can be in `to`: the caller checked it holds no saves.
    remove_entry(to).map_err(|e| io(to, e))?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if let Err(error) = copy_entry(from, to) {
        let _ = remove_entry(to);
        return Err(io(from, error));
    }
    // Everything is in `to` now; a copy left behind in `from` is harmless, so it is not an error.
    if let Err(error) = remove_entry(from) {
        log::warn!("The saves were copied out of {} but it could not be removed: {error}", from.display());
    }
    Ok(())
}

/// Removes `folder` when nothing but hidden files (such as Finder's `.DS_Store`) is left in it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn remove_empty_folder(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let empty = entries.filter_map(Result::ok).all(|entry| entry.file_name().to_string_lossy().starts_with('.'));
    if empty {
        let _ = fs::remove_dir_all(folder);
    }
}

/// Whether a game from the runtime at `executable` is running that this launcher did not start, such
/// as one an earlier run of it did. The runtime's short runs for this launcher (reading the
/// achievements) are not a game, and the games it starts are in its own process list.
#[cfg(unix)]
pub fn runtime_running(executable: &Path) -> bool {
    use std::process::Command;
    // `pgrep -f` matches the full command line, which starts with the executable's path.
    let Ok(found) = Command::new("pgrep").arg("-f").arg(executable).output() else {
        return false;
    };
    let ours = std::process::id().to_string();
    String::from_utf8_lossy(&found.stdout).split_whitespace().any(|pid| {
        // A process that ended meanwhile has no parent to show, and does not count either.
        match Command::new("ps").args(["-o", "ppid=", "-p", pid]).output() {
            Ok(parent) => {
                let parent = String::from_utf8_lossy(&parent.stdout).trim().to_owned();
                !parent.is_empty() && parent != ours
            }
            Err(_) => true,
        }
    })
}

/// Whether a game from the runtime at `executable` is running, including one started by an earlier
/// run of the launcher (the launcher's own process list starts empty).
#[cfg(windows)]
pub fn runtime_running(executable: &Path) -> bool {
    /// Windows does not let the file of a running program be opened to write.
    const ERROR_SHARING_VIOLATION: i32 = 32;
    fs::OpenOptions::new().write(true).open(executable).is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

/// Held while the launcher changes the saves and while it starts a game, so that neither happens in
/// the middle of the other.
static IN_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Waits until nothing else in the launcher uses the saves, and keeps it so until it is dropped.
pub fn hold() -> std::sync::MutexGuard<'static, ()> {
    // Nothing is left half done in memory by an operation that panicked: the files say how it was.
    IN_USE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `work` on `save` with the game closed (`game_running` says whether it is), once any
/// replacement of it that was cut is over. Refused with `GameRunning` otherwise.
pub fn with_game_closed<T>(
    save: &Path,
    game_running: impl FnOnce() -> bool,
    work: impl FnOnce() -> Result<T, SavesError>,
) -> Result<T, SavesError> {
    let _held = hold();
    if game_running() {
        return Err(SavesError::GameRunning("the game is running".into()));
    }
    save_files::recover(save)?;
    work()
}

/// The state of the game's saves, sent to the interface as JSON; the interface words it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveStatus {
    pub has_saves: bool,
    pub checkpoint_count: usize,
    pub is_corrupted: bool,
    /// "ok", "corrupted" or "empty".
    pub status: String,
    pub save_path: String,
    /// When a checkpoint was last written, in milliseconds since 1970 (UTC).
    pub last_saved_ms: Option<u64>,
    pub backups: Vec<BackupInfo>,
}

/// Where the content packages and headers of the save in `save` are, whether they exist or not.
fn content_dir(save: &Path) -> PathBuf {
    save_files::within(save, save_files::CONTENT)
}

fn millis(time: std::time::SystemTime) -> Option<u64> {
    time.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
}

/// What the saves folder holds: whether there is anything at all, the checkpoint files with data,
/// whether a save is broken, and when a checkpoint was last written.
struct SavesScan {
    has_saves: bool,
    checkpoint_count: usize,
    is_corrupted: bool,
    latest_time: Option<std::time::SystemTime>,
}

/// Looks through the content packages and headers in `content_dir`.
///
/// The game makes a profile's checkpoint slots as empty (0-byte) files when the profile is first
/// used and fills them when it saves, so an empty file is a free slot, not damage. A save is
/// broken only when a header has no package with files behind it, which is what keeps the game
/// from loading it and what repairing removes (see orphaned_headers).
fn scan_saves(content_dir: &Path) -> SavesScan {
    let headers_dir = content_dir.join("Headers").join("00000001");
    let packages_dir = content_dir.join("00000001");
    let mut scan = SavesScan { has_saves: false, checkpoint_count: 0, is_corrupted: false, latest_time: None };

    if let Ok(entries) = fs::read_dir(&headers_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            scan.has_saves = true;
            if let Ok(mtime) = path.metadata().and_then(|meta| meta.modified()) {
                scan.latest_time = Some(scan.latest_time.map_or(mtime, |prev| prev.max(mtime)));
            }
        }
    }
    scan.is_corrupted = !orphaned_headers(&headers_dir, &packages_dir).is_empty();

    if let Ok(entries) = fs::read_dir(&packages_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            scan.has_saves = true;
            if let Ok(files) = fs::read_dir(&path) {
                scan.checkpoint_count += files
                    .flatten()
                    .filter(|file| file.metadata().map(|meta| meta.len() > 0).unwrap_or(false))
                    .count();
            }
        }
    }
    scan
}

/// Inspects the current state of saved games.
pub fn inspect_saves(backups: &Store, saves_dir: &Path) -> SaveStatus {
    let content_dir = content_dir(saves_dir);
    let SavesScan { has_saves, checkpoint_count, is_corrupted, latest_time } = scan_saves(&content_dir);

    let status = if is_corrupted {
        "corrupted"
    } else if has_saves && checkpoint_count > 0 {
        "ok"
    } else {
        "empty"
    };

    SaveStatus {
        has_saves,
        checkpoint_count,
        is_corrupted,
        status: status.to_string(),
        save_path: content_dir.to_string_lossy().to_string(),
        last_saved_ms: latest_time.and_then(millis),
        backups: backups.list(),
    }
}

/// Headers in `headers_dir` whose content package in `packages_dir` is missing or empty, each with
/// the package folder (which may not exist).
fn orphaned_headers(headers_dir: &Path, packages_dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut orphans = Vec::new();
    let Ok(entries) = fs::read_dir(headers_dir) else {
        return orphans;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let pkg_dir = packages_dir.join(file_stem);
        let is_orphan = if !pkg_dir.exists() {
            true
        } else if pkg_dir.is_dir() {
            fs::read_dir(&pkg_dir).map(|e| e.count()).unwrap_or(0) == 0
        } else {
            false
        };
        if is_orphan {
            orphans.push((path, pkg_dir));
        }
    }
    orphans
}

/// Removes orphaned headers and their empty package folders, and returns how many. Only runs when
/// the player asks for it, and backs the saves up first: nothing is deleted if the backup fails.
pub fn repair_saves(backups: &Store, saves_dir: &Path) -> Result<usize, SavesError> {
    let content_dir = content_dir(saves_dir);
    let headers_dir = content_dir.join("Headers").join("00000001");
    let packages_dir = content_dir.join("00000001");
    let orphans = orphaned_headers(&headers_dir, &packages_dir);
    if !orphans.is_empty() {
        backups.create(saves_dir, BackupKind::BeforeRepair)?;
    }
    let removed = orphans.len();
    for (header, pkg_dir) in orphans {
        let _ = fs::remove_file(&header);
        if pkg_dir.exists() {
            let _ = fs::remove_dir_all(&pkg_dir);
        }
    }
    Ok(removed)
}

/// Opens the saves directory in the system file manager.
pub fn open_saves_folder_internal(saves_dir: &Path) -> Result<(), String> {
    let dir = content_dir(saves_dir);
    let _ = fs::create_dir_all(&dir);

    #[cfg(target_os = "linux")]
    {
        crate::host_env::use_host_env(&mut std::process::Command::new("xdg-open"))
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempFolder;

    /// A user data folder as the runtime writes it: a checkpoint, a profile and a shader cache.
    fn fake_user_data(dir: &Path) {
        fs::create_dir_all(dir.join("B13EBABEBABEBABE/4D5308AB/00000001/GearsCheckpoint")).unwrap();
        fs::write(dir.join("B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat"), b"save").unwrap();
        fs::create_dir_all(dir.join("4D5308AB/profile/Marcus")).unwrap();
        fs::create_dir_all(dir.join("cache/shaders")).unwrap();
    }

    #[test]
    fn empty_checkpoint_slots_are_not_broken_saves() {
        let dir = TempFolder::new("saves-scan");
        let content = dir.join("content");
        // A profile that never saved the campaign: its header, its package, and the three slots the
        // game makes empty.
        fs::create_dir_all(content.join("Headers/00000001")).unwrap();
        fs::write(content.join("Headers/00000001/GearsCheckpoint.header"), b"header").unwrap();
        fs::create_dir_all(content.join("00000001/GearsCheckpoint")).unwrap();
        for slot in 0..3 {
            fs::write(content.join(format!("00000001/GearsCheckpoint/GearsCheckpoint{slot}.sav")), b"").unwrap();
        }
        let scan = scan_saves(&content);
        assert!(scan.has_saves && !scan.is_corrupted);
        assert_eq!(scan.checkpoint_count, 0);

        // Once the game saves, the slot counts as a checkpoint.
        fs::write(content.join("00000001/GearsCheckpoint/GearsCheckpoint0.sav"), b"save").unwrap();
        let scan = scan_saves(&content);
        assert!(!scan.is_corrupted);
        assert_eq!(scan.checkpoint_count, 1);

        // A header whose package is gone is broken, as repairing sees it.
        fs::write(content.join("Headers/00000001/PlayerStorage.dat.header"), b"header").unwrap();
        assert!(scan_saves(&content).is_corrupted);
    }

    #[test]
    fn the_default_folder_is_in_the_app_data_folder_on_macos_only() {
        let app_data = Path::new("/Users/p/Library/Application Support/com.gears3azura.launcher");
        assert_eq!(default_folder_for(app_data, true), app_data.join("Saves"));
        assert_eq!(default_folder_for(app_data, false), documents_folder());
        assert!(documents_folder().ends_with(DOCUMENTS_SAVES));
    }

    /// A player's home for the move out of Documents: the Documents saves folder and the
    /// launcher's data folder, side by side in a temp folder.
    struct DocumentsCase {
        root: TempFolder,
        documents: PathBuf,
        app_data: PathBuf,
    }

    const IDENTITY: &[u8] = b"key_seed = \"0123456789abcdef\"\n";

    impl DocumentsCase {
        /// With saves (and an `identity.toml`) in Documents when `with_saves`.
        fn new(name: &str, with_saves: bool) -> Self {
            let root = TempFolder::new(name);
            let documents = root.join("Documents/Games Saves/Gears3-Azura");
            let app_data = root.join("app");
            fs::create_dir_all(&documents).unwrap();
            if with_saves {
                fake_user_data(&documents);
                fs::write(documents.join("identity.toml"), IDENTITY).unwrap();
            }
            Self { root, documents, app_data }
        }

        fn settings(&self) -> crate::settings::SettingsPaths {
            crate::settings::SettingsPaths::new(&self.app_data)
        }

        fn default(&self) -> PathBuf {
            self.app_data.join("Saves")
        }

        fn backups(&self) -> Store {
            Store::new(&self.app_data)
        }

        fn run(&self, game_running: bool) -> DocumentsMove {
            move_out_of_documents(&self.settings(), &self.documents, &self.default(), &self.backups(), || game_running)
        }
    }

    #[test]
    fn the_old_default_moves_once_with_its_identity() {
        let case = DocumentsCase::new("documents-move", true);

        assert_eq!(case.run(false), DocumentsMove::Moved);
        let saves = case.default();
        assert!(saves.join("B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat").is_file());
        assert!(saves.join("4D5308AB/profile/Marcus").is_dir());
        assert_eq!(fs::read(saves.join("identity.toml")).unwrap(), IDENTITY);
        // Documents keeps nothing: the folder and the emptied "Games Saves" are gone.
        assert!(!case.root.join("Documents/Games Saves").exists());
        // The saves stay in the default folder, which is not recorded as chosen.
        let settings = case.settings();
        assert_eq!(settings.chosen_saves_folder().unwrap(), None);
        assert_eq!(settings.saves_folder().unwrap(), crate::saves::default_folder(&case.app_data));
        assert!(settings.documents_move_done().unwrap());

        // A "Before moving" backup of the saves, without the identity's key.
        let backups = case.backups().list();
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].kind, Some(BackupKind::BeforeMove));
        let copied = crate::test_support::files_in(&case.app_data.join("save-backups").join(&backups[0].id));
        assert!(copied.iter().any(|(path, _)| path == "files/B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat"));
        assert!(copied.iter().all(|(path, text)| !path.contains("identity") && !text.contains("key_seed")));

        // Saves that appear in Documents later are never moved: it ran once.
        fake_user_data(&case.documents);
        assert_eq!(case.run(false), DocumentsMove::NotNeeded);
        assert!(case.documents.join("4D5308AB/profile/Marcus").is_dir());
    }

    #[test]
    fn a_folder_the_player_chose_is_left_alone() {
        let case = DocumentsCase::new("documents-chosen", true);
        let chosen = case.root.join("Elsewhere");
        case.settings().set_saves_folder(&chosen).unwrap();

        let outcome = move_out_of_documents(&case.settings(), &case.documents, &case.default(), &case.backups(), || {
            panic!("a chosen folder needs no check of the game")
        });
        assert_eq!(outcome, DocumentsMove::NotNeeded);
        assert!(case.documents.join("4D5308AB/profile/Marcus").is_dir());
        assert_eq!(case.settings().saves_folder().unwrap(), chosen);
        assert!(!case.default().exists());
        assert!(case.backups().list().is_empty());
    }

    #[test]
    fn a_running_game_keeps_the_saves_in_documents() {
        let case = DocumentsCase::new("documents-running", true);

        assert_eq!(case.run(true), DocumentsMove::KeptGameRunning);
        assert_eq!(fs::read(case.documents.join("identity.toml")).unwrap(), IDENTITY);
        assert!(case.documents.join("4D5308AB/profile/Marcus").is_dir());
        assert!(!case.default().exists());
        // Documents is now the saves folder, so nothing reads the empty default.
        let settings = case.settings();
        assert_eq!(settings.saves_folder().unwrap(), case.documents);
        assert!(settings.documents_move_done().unwrap());
        assert!(case.backups().list().is_empty());
    }

    #[test]
    fn a_failed_move_keeps_the_saves_in_documents() {
        let case = DocumentsCase::new("documents-failed", true);
        // The launcher's data folder is a file, so the default folder cannot be made.
        fs::write(&case.app_data, b"not a folder").unwrap();
        let settings = crate::settings::SettingsPaths::new(&case.root.join("settings"));

        let outcome = move_out_of_documents(&settings, &case.documents, &case.default(), &Store::new(&case.root.join("backups")), || false);
        assert!(matches!(outcome, DocumentsMove::KeptFailed(_)), "{outcome:?}");
        assert_eq!(fs::read(case.documents.join("identity.toml")).unwrap(), IDENTITY);
        assert!(case.documents.join("B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat").is_file());
        assert_eq!(settings.saves_folder().unwrap(), case.documents);
        assert!(settings.documents_move_done().unwrap());
    }

    #[test]
    fn saves_already_in_the_default_are_not_replaced() {
        let case = DocumentsCase::new("documents-occupied", true);
        fs::create_dir_all(case.default().join("4D5308AB")).unwrap();

        assert!(matches!(case.run(false), DocumentsMove::KeptFailed(_)));
        assert!(case.documents.join("4D5308AB/profile/Marcus").is_dir());
        assert!(case.default().join("4D5308AB").is_dir());
        assert_eq!(case.settings().saves_folder().unwrap(), case.documents);
    }

    #[test]
    fn other_games_saves_keep_their_folder() {
        let case = DocumentsCase::new("documents-siblings", true);
        let ghost = case.root.join("Documents/Games Saves/Destiny-Ghost");
        fs::create_dir_all(&ghost).unwrap();

        assert_eq!(case.run(false), DocumentsMove::Moved);
        assert!(!case.documents.exists());
        assert!(ghost.is_dir());
    }

    #[test]
    fn an_old_default_without_saves_is_removed_only_when_empty() {
        let empty = DocumentsCase::new("documents-empty", false);
        fs::write(empty.documents.join(".DS_Store"), b"").unwrap();
        assert_eq!(empty.run(false), DocumentsMove::NotNeeded);
        assert!(!empty.documents.exists());
        assert!(empty.settings().documents_move_done().unwrap());
        assert_eq!(empty.settings().chosen_saves_folder().unwrap(), None);

        // A cache is not a save, so there is nothing to move, but it is not deleted either.
        let cached = DocumentsCase::new("documents-cache", false);
        fs::create_dir_all(cached.documents.join("cache/shaders")).unwrap();
        assert_eq!(cached.run(false), DocumentsMove::NotNeeded);
        assert!(cached.documents.join("cache/shaders").is_dir());
    }

    #[test]
    fn moves_saves_but_not_the_cache() {
        let from = TempFolder::new("saves-from");
        let to = TempFolder::new("saves-to");
        fake_user_data(&from);

        assert_eq!(move_saves(&from, &to.join("Saves"), false).unwrap(), 2);
        assert!(to.join("Saves/B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat").is_file());
        assert!(to.join("Saves/4D5308AB/profile/Marcus").is_dir());
        assert!(!to.join("Saves/cache").exists());
        assert!(from.join("cache/shaders").is_dir());
        assert!(!has_saves(&from));
    }

    #[test]
    fn asks_before_replacing_saves() {
        let from = TempFolder::new("replace-from");
        let to = TempFolder::new("replace-to");
        fake_user_data(&from);
        fs::create_dir_all(to.join("4D5308AB")).unwrap();

        assert!(matches!(move_saves(&from, &to, false), Err(SavesError::DestinationHasSaves(_))));
        assert!(has_saves(&from));
        assert_eq!(move_saves(&from, &to, true).unwrap(), 2);
        assert!(to.join("4D5308AB/profile/Marcus").is_dir());
    }

    #[test]
    fn refuses_a_folder_inside_the_other() {
        let from = TempFolder::new("saves-nested");
        fake_user_data(&from);
        assert_eq!(move_saves(&from, &from.join("inner"), false), Err(SavesError::NestedFolders));
        assert_eq!(move_saves(&from, &from, false).unwrap(), 0);
    }

    /// The kinds and level file of the backups `made` in `app`.
    fn copied(app: &Path, made: &[BackupInfo]) -> Vec<(Option<BackupKind>, String)> {
        let level = "files/B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat";
        let text = |id: &str| fs::read_to_string(app.join("save-backups").join(id).join(level)).unwrap();
        made.iter().map(|backup| (backup.kind, text(&backup.id))).collect()
    }

    #[test]
    fn moving_backs_up_the_saves_that_leave() {
        let dir = TempFolder::new("backup-move");
        let (from, to) = (dir.join("from"), dir.join("to"));
        fake_user_data(&from);
        let made = backups_before_move(&Store::new(&dir), &from, &to, false).unwrap();
        assert_eq!(copied(&dir, &made), [(Some(BackupKind::BeforeMove), "save".to_owned())]);
        // The backup leaves the saves where they are: moving them is still move_saves's job.
        assert!(has_saves(&from));
    }

    #[test]
    fn replacing_also_backs_up_the_saves_it_overwrites() {
        let dir = TempFolder::new("backup-replace");
        let (from, to) = (dir.join("from"), dir.join("to"));
        fake_user_data(&from);
        fake_user_data(&to);
        fs::write(to.join("B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat"), b"older save").unwrap();
        let made = backups_before_move(&Store::new(&dir), &from, &to, true).unwrap();
        let expected = [(Some(BackupKind::BeforeMove), "save".to_owned()), (Some(BackupKind::BeforeReplace), "older save".to_owned())];
        assert_eq!(copied(&dir, &made), expected);
    }

    #[test]
    fn a_move_that_does_nothing_or_is_refused_makes_no_backup() {
        let dir = TempFolder::new("backup-none");
        let (backups, from, to, empty) = (Store::new(&dir), dir.join("from"), dir.join("to"), dir.join("empty"));
        fake_user_data(&from);
        fake_user_data(&to);
        // A destination with saves and no replace: move_saves will ask first.
        assert!(backups_before_move(&backups, &from, &to, false).unwrap().is_empty());
        // The same folder, nested folders and nothing to move.
        assert!(backups_before_move(&backups, &from, &from, true).unwrap().is_empty());
        assert!(backups_before_move(&backups, &from, &from.join("inner"), true).unwrap().is_empty());
        assert!(backups_before_move(&backups, &empty, &to, true).unwrap().is_empty());
        assert!(backups.list().is_empty());
    }

    #[test]
    fn a_failed_backup_stops_before_anything_moves() {
        let dir = TempFolder::new("backup-fails");
        let (from, to) = (dir.join("from"), dir.join("to"));
        fake_user_data(&from);
        // A file where the launcher's data folder should be: the backup cannot be made.
        fs::write(dir.join("app"), b"not a folder").unwrap();
        let made = backups_before_move(&Store::new(&dir.join("app")), &from, &to, false);
        assert!(matches!(made, Err(SavesError::BackupFailed(_))), "{made:?}");
        assert!(has_saves(&from));
        assert!(!to.exists());
    }

    #[test]
    fn a_running_game_refuses_every_change() {
        let dir = TempFolder::new("game-running");
        fake_user_data(&dir);
        let refused = with_game_closed(&dir, || true, || -> Result<(), SavesError> { panic!("the save was touched") });
        assert!(matches!(refused, Err(SavesError::GameRunning(_))), "{refused:?}");
        assert_eq!(with_game_closed(&dir, || false, || Ok(7)), Ok(7));
    }

    #[test]
    fn a_running_program_is_found_by_its_file() {
        let dir = TempFolder::new("runtime-running");
        assert!(!runtime_running(&dir.join("no such program")));
        #[cfg(windows)]
        assert!(runtime_running(&std::env::current_exe().unwrap()));
        #[cfg(unix)]
        {
            use std::io::BufRead;
            // The shell under names no other process has. Unlike the system's small programs, which
            // may all be one that goes by its name, it runs under any. It waits for a line that never
            // comes, with no process of its own.
            const WAITS: &str = "read line";
            let (theirs, ours) = (dir.join("their-game"), dir.join("our-game"));
            for program in [&theirs, &ours] {
                std::os::unix::fs::symlink("/bin/sh", program).unwrap();
            }
            // One started by another process, which says its number, and one by this one.
            let mut other = std::process::Command::new("/bin/sh")
                .args(["-c", "exec 3<&0; \"$0\"/their-game -c \"$1\" <&3 & echo $!; wait"])
                .arg(&*dir)
                .arg(WAITS)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut number = String::new();
            std::io::BufReader::new(other.stdout.take().unwrap()).read_line(&mut number).unwrap();
            let mut child = std::process::Command::new(&ours).args(["-c", WAITS]).stdin(std::process::Stdio::piped()).spawn().unwrap();
            // The shell says the number before the program itself has started.
            let started = std::time::Instant::now();
            while !runtime_running(&theirs) && started.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let found = (runtime_running(&theirs), runtime_running(&ours));
            let _ = std::process::Command::new("kill").arg(number.trim()).status();
            child.kill().unwrap();
            child.wait().unwrap();
            other.wait().unwrap();
            assert_eq!(found, (true, false));
        }
    }

    #[test]
    fn repairing_backs_up_first_and_removes_only_what_is_broken() {
        let dir = TempFolder::new("repair");
        let (saves, app) = (dir.join("Saves"), dir.join("app"));
        crate::test_support::example_save(&saves, "old", true);
        assert_eq!(repair_saves(&Store::new(&app), &saves), Ok(0));
        assert!(Store::new(&app).list().is_empty(), "nothing to repair needs no backup");
        let package = content_dir(&saves).join("00000001/GearsCheckpoint");
        fs::remove_dir_all(&package).unwrap();
        // Without a backup nothing is removed.
        fs::write(dir.join("blocked"), b"not a folder").unwrap();
        let before = crate::test_support::files_in(&saves);
        assert!(repair_saves(&Store::new(&dir.join("blocked")), &saves).is_err());
        assert_eq!(crate::test_support::files_in(&saves), before);
        assert_eq!(repair_saves(&Store::new(&app), &saves), Ok(1));
        assert!(!content_dir(&saves).join("Headers/00000001/GearsCheckpoint.header").exists());
        assert!(content_dir(&saves).join("Headers/00000001/PlayerStorage.dat.header").exists());
        assert_eq!(Store::new(&app).list().iter().map(|b| b.kind).collect::<Vec<_>>(), [Some(BackupKind::BeforeRepair)]);
    }

    #[test]
    fn a_save_without_level_or_checkpoints_is_not_looked_for_elsewhere() {
        // With only profiles, the content folder is still the game's, not the one that holds them.
        let dir = TempFolder::new("content-dir");
        fs::create_dir_all(dir.join("4D5308AB/profile/Marcus")).unwrap();
        assert!(content_dir(&dir).ends_with("B13EBABEBABEBABE/4D5308AB"));
    }
}
