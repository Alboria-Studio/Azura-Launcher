//! Backups of a save, restoring one, and erasing the save.
//!
//! A backup is a folder of the launcher's `save-backups`: `backup.json` says when and why it was
//! made, whose save it is and the size and SHA-256 of each file, and `files/` holds the copies, all
//! of the player's files (`save_files.rs`) and nothing else. It is made under a hidden name and
//! renamed when it is complete, so a backup in the list is always whole.
//!
//! Launchers up to 0.8.1 made theirs in `backups`, with only the level, medals and checkpoints.
//! They still show and restore; new ones go elsewhere, so that an older launcher does not list a
//! form it cannot restore.
//!
//! Nothing is replaced before a copy of it is complete: a restore, a reset or a repair that cannot
//! make it does not go on. Those copies are not among the 10 kept of the player's own.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Deserializer, Serialize};

use crate::save_files::{self, Scope, Source, StageError, StoredFile, disk};
use crate::saves::SavesError;

/// Backups kept of those the player made: making one removes the oldest beyond this many.
pub const MAX_BACKUPS: usize = 10;
/// The same, apart, for those the launcher made, which besides stay for RECENT_MS.
const MAX_AUTOMATIC: usize = 10;
const RECENT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

const FOLDER: &str = "save-backups";
/// Where launchers up to 0.8.1 keep theirs.
const OLD_FOLDER: &str = "backups";
const DESCRIPTION: &str = "backup.json";
const FILES: &str = "files";
const FORMAT: u32 = 1;
/// How the name of a backup being made starts.
const UNFINISHED: &str = ".unfinished-";

/// Why a backup was made: by the player, or by the launcher before it changed the saves. Its tag
/// ends the name of a backup of a launcher up to 0.8.1 (`backup_<seconds>_<tag>`) and is part of
/// the others' (`backup_<milliseconds>_<tag>_<random>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupKind {
    Manual,
    BeforeRepair,
    BeforeReset,
    /// The saves being moved to another folder, made before they leave.
    BeforeMove,
    /// A save about to be replaced: by the one a move brings, or by a backup being restored.
    BeforeReplace,
}

impl BackupKind {
    const ALL: [BackupKind; 5] =
        [BackupKind::Manual, BackupKind::BeforeRepair, BackupKind::BeforeReset, BackupKind::BeforeMove, BackupKind::BeforeReplace];

    fn tag(self) -> &'static str {
        match self {
            BackupKind::Manual => "manual",
            BackupKind::BeforeRepair => "auto_before_repair",
            BackupKind::BeforeReset => "auto_before_reset",
            BackupKind::BeforeMove => "auto_before_move",
            BackupKind::BeforeReplace => "auto_before_replace",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.tag() == tag)
    }
}

/// A save backup, sent to the interface as JSON; the interface words and formats it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    /// Its folder name, which restoring it takes.
    pub id: String,
    /// When it was made, in milliseconds since 1970 (UTC).
    pub created_ms: Option<u64>,
    /// Why it was made; `None` when the launcher does not know.
    pub kind: Option<BackupKind>,
    pub size_bytes: u64,
    /// Whether it holds the whole save; one of a launcher up to 0.8.1 has no finished chapters or
    /// achievements.
    pub complete: bool,
}

/// `backup.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Description {
    format: u32,
    created_ms: u64,
    /// `None` for a kind of a later launcher.
    #[serde(deserialize_with = "known_kind")]
    kind: Option<BackupKind>,
    /// The launcher that made it.
    version: String,
    /// The Alboria account the save belongs to, when it has one.
    #[serde(default)]
    owner: Option<i64>,
    files: Vec<StoredFile>,
}

fn known_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<BackupKind>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

/// The launcher's backups.
#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
    old: PathBuf,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The size of the files in `path`, for the list only.
fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?)))
        .map(|(path, meta)| if meta.is_dir() { dir_size(&path) } else { meta.len() })
        .sum()
}

/// The folders in `folder` with a backup's name, hidden ones left out.
fn folders_in(folder: &Path) -> Vec<(String, PathBuf)> {
    fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
                .filter(|(name, _)| !name.starts_with('.'))
                .collect()
        })
        .unwrap_or_default()
}

/// What the name of a backup of a launcher up to 0.8.1 says about it: `backup_<seconds>_<tag>`.
fn old_info(id: String, path: &Path) -> BackupInfo {
    let (seconds, tag) = id.strip_prefix("backup_").and_then(|rest| rest.split_once('_')).unzip();
    BackupInfo {
        created_ms: seconds.and_then(|s| s.parse::<u64>().ok()).and_then(|s| s.checked_mul(1000)),
        kind: tag.and_then(BackupKind::from_tag),
        size_bytes: dir_size(path),
        complete: false,
        id,
    }
}

fn read_description(backup: &Path) -> io::Result<Description> {
    Ok(serde_json::from_slice(&fs::read(backup.join(DESCRIPTION))?)?)
}

impl Store {
    /// The backups in the launcher's data folder.
    pub fn new(app_data: &Path) -> Self {
        Self { folder: app_data.join(FOLDER), old: app_data.join(OLD_FOLDER) }
    }

    /// Every backup, newest first. One whose description cannot be read is listed without a kind.
    pub fn list(&self) -> Vec<BackupInfo> {
        let mut all: Vec<BackupInfo> = folders_in(&self.folder)
            .into_iter()
            .map(|(id, path)| {
                let described = read_description(&path).ok();
                BackupInfo {
                    created_ms: described.as_ref().map(|d| d.created_ms),
                    kind: described.as_ref().and_then(|d| d.kind),
                    size_bytes: dir_size(&path.join(FILES)),
                    complete: true,
                    id,
                }
            })
            .collect();
        let known: HashSet<String> = all.iter().map(|backup| backup.id.clone()).collect();
        let old = folders_in(&self.old).into_iter().filter(|(id, _)| !known.contains(id));
        all.extend(old.map(|(id, path)| old_info(id, &path)));
        all.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.id.cmp(&a.id)));
        all
    }

    /// Copies every file of `save` into a new backup; `None` when the save has none. An error leaves
    /// no backup, and whatever it was made for must not go on.
    pub fn create(&self, save: &Path, kind: BackupKind) -> Result<Option<BackupInfo>, SavesError> {
        save_files::recover(save).map_err(|error| SavesError::BackupFailed(error.to_string()))?;
        self.copy(save, kind)
    }

    /// `create` for a save known to be whole, with a replacement staged in it or not.
    fn copy(&self, save: &Path, kind: BackupKind) -> Result<Option<BackupInfo>, SavesError> {
        let failed = |error: io::Error| SavesError::BackupFailed(error.to_string());
        let paths = save_files::list(save).map_err(failed)?;
        if paths.is_empty() {
            return Ok(None);
        }
        let mut random = [0u8; 4];
        SystemRandom::new().fill(&mut random).map_err(|_| failed(io::Error::other("no random numbers from the system")))?;
        let created_ms = now_ms();
        let id = format!("backup_{created_ms}_{}_{:08x}", kind.tag(), u32::from_be_bytes(random));
        self.remove_unfinished();
        let unfinished = self.folder.join(format!("{UNFINISHED}{id}"));
        let made = save_files::copy_out(save, &paths, &unfinished.join(FILES)).and_then(|files| {
            let size_bytes = files.iter().map(|file| file.size).sum();
            let version = env!("CARGO_PKG_VERSION").to_owned();
            let description = Description { format: FORMAT, created_ms, kind: Some(kind), version, owner: None, files };
            let text = serde_json::to_vec_pretty(&description).map_err(io::Error::other)?;
            save_files::write_whole(&unfinished.join(DESCRIPTION), &text)?;
            save_files::rename(&unfinished, &self.folder.join(&id))?;
            Ok(size_bytes)
        });
        let size_bytes = made.map_err(|error| {
            // What cannot be removed now goes with the next backup.
            let _ = disk::step().and_then(|()| fs::remove_dir_all(&unfinished));
            failed(error)
        })?;
        self.prune(created_ms);
        Ok(Some(BackupInfo { id, created_ms: Some(created_ms), kind: Some(kind), size_bytes, complete: true }))
    }

    /// Removes what a backup that was cut left behind.
    fn remove_unfinished(&self) {
        for entry in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(UNFINISHED) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    /// Removes the oldest backups beyond those kept. Those of launchers up to 0.8.1, and those this
    /// launcher cannot tell the kind of, stay.
    fn prune(&self, now: u64) {
        let ours = || self.list().into_iter().filter(|backup| backup.complete);
        let manual = ours().filter(|backup| backup.kind == Some(BackupKind::Manual)).skip(MAX_BACKUPS);
        let automatic = ours()
            .filter(|backup| backup.kind.is_some_and(|kind| kind != BackupKind::Manual))
            .skip(MAX_AUTOMATIC)
            .filter(|backup| backup.created_ms.is_some_and(|made| made.saturating_add(RECENT_MS) < now));
        for old in manual.chain(automatic) {
            // Out of the list in one step first, so that a removal that is cut leaves no broken one.
            let removed = self.folder.join(format!("{UNFINISHED}{}", old.id));
            if fs::rename(self.folder.join(&old.id), &removed).is_ok() {
                let _ = fs::remove_dir_all(removed);
            }
        }
    }

    /// The files of the backup `id` and what they replace in a save.
    fn contents(&self, id: &str) -> Result<(Vec<Source>, Scope), SavesError> {
        // Only a backup of the two folders: an id with a path in it names none.
        let named = !id.is_empty() && !id.starts_with('.') && !id.contains(['/', '\\', ':']);
        let (new, old) = (self.folder.join(id), self.old.join(id));
        if named && new.is_dir() {
            let damaged = |detail: String| SavesError::BackupDamaged(detail);
            let description = read_description(&new).map_err(|e| damaged(format!("{DESCRIPTION}: {e}")))?;
            if description.format != FORMAT {
                return Err(damaged(format!("{DESCRIPTION}: format {}", description.format)));
            }
            if description.files.is_empty() {
                return Err(damaged(format!("{DESCRIPTION}: no files")));
            }
            let files = new.join(FILES);
            let source = |file: StoredFile| Source {
                file: save_files::within(&files, &file.path),
                path: file.path.clone(),
                expected: Some(file),
            };
            return Ok((description.files.into_iter().map(source).collect(), Scope::Whole));
        }
        if named && old.is_dir() {
            // With no level or checkpoints in the save, those launchers copied its profiles instead.
            let profiles = old.join("profile");
            let (folder, path) =
                if profiles.is_dir() { (profiles, save_files::PROFILES) } else { (old, save_files::CONTENT) };
            let sources = save_files::sources_in(&folder, path)?;
            if sources.is_empty() {
                return Err(SavesError::BackupDamaged(format!("{id}: no files")));
            }
            return Ok((sources, Scope::Folder(path)));
        }
        Err(SavesError::BackupMissing(id.to_owned()))
    }

    /// Puts the backup `id` in the place of `save`. The backup is checked and copied beside the save
    /// first, then the save itself is backed up, and only then do they change places.
    pub fn restore(&self, save: &Path, id: &str) -> Result<(), SavesError> {
        let (sources, scope) = self.contents(id)?;
        let staged = save_files::stage(save, &sources, scope).map_err(|error| match error {
            StageError::Damaged(detail) => SavesError::BackupDamaged(detail),
            StageError::Io(error) => error.into(),
        })?;
        self.replace(save, staged, BackupKind::BeforeReplace)
    }

    /// Erases every file of `save`, after backing it up.
    pub fn reset(&self, save: &Path) -> Result<(), SavesError> {
        let nothing = save_files::stage(save, &[], Scope::Whole).map_err(|error| match error {
            StageError::Damaged(detail) => SavesError::Io(detail),
            StageError::Io(error) => error.into(),
        })?;
        self.replace(save, nothing, BackupKind::BeforeReset)
    }

    fn replace(&self, save: &Path, staged: save_files::Staged, kind: BackupKind) -> Result<(), SavesError> {
        self.copy(save, kind)?;
        Ok(staged.commit()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_files::disk::faults::{self, Fault};
    use crate::test_support::{EXAMPLE_KEY, TempFolder, example_files, example_save, files_in};

    struct Case {
        root: TempFolder,
        save: PathBuf,
        store: Store,
    }

    impl Case {
        /// A save marked "old", in the layout by seat or in the one of versions up to 0.8.1.
        fn new(name: &str, by_seat: bool) -> Self {
            let root = TempFolder::new(name);
            let save = root.join("Saves");
            example_save(&save, "old", by_seat);
            Self { store: Store::new(&root.join("app")), save, root }
        }

        /// The player's files of the save, as they are now.
        fn player_files(&self) -> Vec<(String, String)> {
            files_in(&self.save).into_iter().filter(|(path, _)| save_files::is_save_file(path)).filter(|(path, _)| !path.contains("/.")).collect()
        }

        /// Everything in the save's folder that is neither the player's nor about the old files.
        fn other_files(&self) -> Vec<(String, String)> {
            files_in(&self.save)
                .into_iter()
                .filter(|(path, _)| !save_files::is_save_file(path) && !path.starts_with("4D5308AB/"))
                .filter(|(path, _)| path != "azura-save/checks.toml" && !path.starts_with("azura-save/good/"))
                .collect()
        }

        fn files_of(&self, backup: &BackupInfo) -> Vec<(String, String)> {
            files_in(&self.store.folder.join(&backup.id).join(FILES))
        }

        fn kinds(&self) -> Vec<Option<BackupKind>> {
            self.store.list().into_iter().map(|backup| backup.kind).collect()
        }

        /// Changes the save to one marked "new", with one file more and one less.
        fn play(&self, by_seat: bool) {
            example_save(&self.save, "new", by_seat);
            fs::create_dir_all(self.save.join("4D5308AB/profile/Baird Test")).unwrap();
            fs::write(self.save.join("4D5308AB/profile/Baird Test/63E83FFF"), "new name").unwrap();
            fs::remove_file(self.save.join("finds/4D5308AB.toml")).unwrap();
        }
    }

    #[test]
    fn a_backup_holds_the_whole_save_and_nothing_else() {
        for by_seat in [false, true] {
            let case = Case::new("backup-whole", by_seat);
            let before = files_in(&case.save);
            let made = case.store.create(&case.save, BackupKind::Manual).unwrap().unwrap();
            assert_eq!(case.files_of(&made), example_files("old", by_seat));
            assert_eq!(files_in(&case.save), before, "a backup changes nothing");
            assert_eq!((made.kind, made.complete), (Some(BackupKind::Manual), true));
            assert_eq!(case.store.list(), [made.clone()]);
            assert_eq!(made.size_bytes, example_files("old", by_seat).iter().map(|(_, text)| text.len() as u64).sum::<u64>());
        }
    }

    #[test]
    fn the_identity_is_in_no_copy() {
        let case = Case::new("backup-identity", true);
        let made = case.store.create(&case.save, BackupKind::Manual).unwrap().unwrap();
        case.play(true);
        case.store.restore(&case.save, &made.id).unwrap();
        case.store.reset(&case.save).unwrap();
        let copies = files_in(&case.root.join("app"));
        assert!(copies.len() > 30, "three backups: {}", copies.len());
        for (path, text) in copies {
            assert!(!path.contains("identity") && !text.contains(EXAMPLE_KEY) && !text.contains("identity"), "{path}");
        }
        // The installation keeps its own.
        assert!(fs::read_to_string(case.save.join("identity.toml")).unwrap().contains(EXAMPLE_KEY));
    }

    #[test]
    fn restoring_puts_the_whole_save_back_and_keeps_a_copy_of_the_other() {
        for by_seat in [false, true] {
            let case = Case::new("restore-whole", by_seat);
            let made = case.store.create(&case.save, BackupKind::Manual).unwrap().unwrap();
            case.play(true);
            let (played, others) = (case.player_files(), case.other_files());
            case.store.restore(&case.save, &made.id).unwrap();
            assert_eq!(case.player_files(), example_files("old", by_seat));
            assert_eq!(case.other_files(), others, "nothing else in the folder changes");
            // What the runtime knew of the replaced files goes with them.
            assert!(!case.save.join("azura-save/checks.toml").exists() && !case.save.join("azura-save/good").exists());
            assert!(!case.save.join("azura-save/swap").exists());
            let kept = case.store.list().into_iter().find(|backup| backup.kind == Some(BackupKind::BeforeReplace)).unwrap();
            assert_eq!(case.files_of(&kept), played);
        }
    }

    #[test]
    fn a_reset_leaves_nothing_of_the_save_and_a_copy_of_all_of_it() {
        let case = Case::new("reset", true);
        let others = case.other_files();
        case.store.reset(&case.save).unwrap();
        assert_eq!(case.player_files(), []);
        assert_eq!(case.other_files(), others);
        assert!(!case.save.join("azura-save/good").exists());
        let kept = case.store.list();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].kind, Some(BackupKind::BeforeReset));
        assert_eq!(case.files_of(&kept[0]), example_files("old", true));
        // It can be put back, and a save with nothing in it needs no copy.
        case.store.reset(&case.save).unwrap();
        assert_eq!(case.store.list().len(), 1);
        case.store.restore(&case.save, &kept[0].id).unwrap();
        assert_eq!(case.player_files(), example_files("old", true));
    }

    /// Runs `work` failing at each of its steps on the disk in turn, and then `check` on the case
    /// with the result and the fault. Every step is tried, and the count is checked not to be small.
    fn at_every_step(
        name: &str,
        prepare: impl Fn(&Case) -> String,
        work: impl Fn(&Case, &str) -> Result<(), SavesError>,
        check: impl Fn(&Case, Result<(), SavesError>, &str),
    ) {
        for fault in [Fault::Once, Fault::Cut] {
            let mut step = 0;
            loop {
                let case = Case::new(name, true);
                let id = prepare(&case);
                let (result, reached) = faults::with(step, fault, || work(&case, &id));
                if !reached {
                    result.unwrap();
                    break;
                }
                check(&case, result, &format!("{fault:?} at step {step}"));
                step += 1;
            }
            assert!(step > 15, "{name}: only {step} steps");
        }
    }

    /// After a fault: the save is wholly the one before or the one after, once what was cut is over;
    /// it is the one before when the player was told of an error and nothing was cut.
    fn check_whole(case: &Case, result: Result<(), SavesError>, before: &[(String, String)], after: &[(String, String)], at: &str) {
        if at.starts_with("Once") {
            let expected = if result.is_ok() { after } else { before };
            assert_eq!(case.player_files(), expected, "{at}: {result:?}");
        }
        save_files::recover(&case.save).unwrap();
        let now = case.player_files();
        assert!(now == before || now == after, "{at}: {result:?} {now:?}");
        assert!(!case.save.join("azura-save/swap").exists(), "{at}");
        assert!(case.save.join("identity.toml").is_file() && case.save.join("azura-save/save.toml").is_file(), "{at}");
        // Whatever left its place has a whole copy.
        if now == after {
            let copies: Vec<_> = case.store.list().iter().map(|backup| case.files_of(backup)).collect();
            assert!(copies.iter().any(|copy| copy == before), "{at}: no copy of what was replaced");
        }
    }

    #[test]
    fn a_restore_that_fails_or_is_cut_at_any_step_leaves_one_whole_save() {
        let played = {
            let case = Case::new("restore-reference", true);
            case.play(true);
            case.player_files()
        };
        at_every_step(
            "restore-faults",
            |case| {
                let made = case.store.create(&case.save, BackupKind::Manual).unwrap().unwrap();
                case.play(true);
                made.id
            },
            |case, id| case.store.restore(&case.save, id),
            |case, result, at| check_whole(case, result, &played, &example_files("old", true), at),
        );
    }

    #[test]
    fn a_reset_that_fails_or_is_cut_at_any_step_leaves_one_whole_save() {
        at_every_step(
            "reset-faults",
            |_| String::new(),
            |case, _| case.store.reset(&case.save),
            |case, result, at| check_whole(case, result, &example_files("old", true), &[], at),
        );
    }

    #[test]
    fn a_backup_that_fails_or_is_cut_at_any_step_is_not_in_the_list() {
        at_every_step(
            "backup-faults",
            |_| String::new(),
            |case, _| case.store.create(&case.save, BackupKind::Manual).map(|_| ()),
            |case, result, at| {
                assert!(matches!(result, Err(SavesError::BackupFailed(_))), "{at}: {result:?}");
                assert_eq!(case.store.list(), [], "{at}");
                assert_eq!(case.player_files(), example_files("old", true), "{at}");
                // The next one works, and clears what the cut left behind.
                case.store.create(&case.save, BackupKind::Manual).unwrap().unwrap();
                assert_eq!(fs::read_dir(&case.store.folder).unwrap().count(), 1, "{at}");
            },
        );
    }

    #[test]
    fn without_a_copy_nothing_is_replaced_or_erased() {
        let case = Case::new("no-copy", true);
        let made = case.store.create(&case.save, BackupKind::Manual).unwrap().unwrap();
        case.play(true);
        let before = files_in(&case.save);
        // The backups folder is a file, except for the backup being restored.
        let blocked = Store { folder: case.root.join("blocked"), old: case.root.join("old") };
        fs::create_dir_all(&blocked.old).unwrap();
        fs::write(&blocked.folder, "not a folder").unwrap();
        fs::create_dir_all(blocked.old.join("backup_1729000000_manual/00000001")).unwrap();
        fs::write(blocked.old.join("backup_1729000000_manual/00000001/x"), "old").unwrap();
        assert!(matches!(blocked.reset(&case.save), Err(SavesError::BackupFailed(_))));
        assert!(matches!(blocked.restore(&case.save, "backup_1729000000_manual"), Err(SavesError::BackupFailed(_))));
        assert_eq!(files_in(&case.save), before);
        assert_eq!(case.store.list(), [made]);
    }

    #[test]
    fn a_file_kept_only_in_icloud_stops_a_reset() {
        let case = Case::new("icloud", true);
        let file = case.save.join("4D5308AB/player/1/63E83FFF");
        fs::rename(&file, file.with_file_name(".63E83FFF.icloud")).unwrap();
        let before = files_in(&case.save);
        assert!(matches!(case.store.reset(&case.save), Err(SavesError::BackupFailed(_))));
        assert_eq!(files_in(&case.save), before);
    }

    #[test]
    fn a_backup_that_is_not_whole_is_not_restored() {
        type Harm = fn(&Path);
        let harms: [(&str, Harm); 8] = [
            ("a changed byte", |b| fs::write(b.join("files/finds/4D5308AB.toml"), "# OLD finds\n").unwrap()),
            ("a cut file", |b| fs::write(b.join("files/achievements/4D5308AB.toml"), "# old").unwrap()),
            ("a missing file", |b| fs::remove_file(b.join("files/4D5308AB/player/1/63E83FFF")).unwrap()),
            ("no description", |b| fs::remove_file(b.join(DESCRIPTION)).unwrap()),
            ("a cut description", |b| fs::write(b.join(DESCRIPTION), "{\"format\": 1").unwrap()),
            ("a later format", |b| {
                let text = fs::read_to_string(b.join(DESCRIPTION)).unwrap();
                fs::write(b.join(DESCRIPTION), text.replace("\"format\": 1", "\"format\": 2")).unwrap();
            }),
            ("no files listed", |b| {
                fs::write(b.join(DESCRIPTION), r#"{"format":1,"createdMs":1,"kind":"manual","version":"1","files":[]}"#).unwrap();
            }),
            ("a path out of the save", |b| {
                let text = fs::read_to_string(b.join(DESCRIPTION)).unwrap();
                fs::write(b.join(DESCRIPTION), text.replace("finds/4D5308AB.toml", "4D5308AB/player/../../identity.toml")).unwrap();
            }),
        ];
        for (name, harm) in harms {
            let case = Case::new("damaged-backup", true);
            let made = case.store.create(&case.save, BackupKind::Manual).unwrap().unwrap();
            case.play(true);
            harm(&case.store.folder.join(&made.id));
            let before = files_in(&case.save);
            let result = case.store.restore(&case.save, &made.id);
            assert!(matches!(result, Err(SavesError::BackupDamaged(_))), "{name}: {result:?}");
            assert_eq!(files_in(&case.save), before, "{name}");
            assert_eq!(case.store.list().len(), 1, "{name}: still listed, and no other copy made");
        }
    }

    #[test]
    fn only_a_backup_of_the_list_is_restored() {
        let case = Case::new("backup-ids", true);
        fs::create_dir_all(case.root.join("app/save-backups")).unwrap();
        fs::create_dir_all(case.root.join("elsewhere/files")).unwrap();
        for id in ["", ".", "..", "../elsewhere", "..\\elsewhere", "/tmp", "backup_1_manual", ".unfinished-x"] {
            assert!(matches!(case.store.restore(&case.save, id), Err(SavesError::BackupMissing(_))), "{id}");
        }
        assert_eq!(case.player_files(), example_files("old", true));
    }

    #[test]
    fn a_backup_of_an_older_launcher_replaces_only_what_it_holds() {
        let case = Case::new("old-backup", true);
        let old = case.root.join("app/backups/backup_1729000000_auto_before_reset");
        fs::create_dir_all(old.join("00000001/PlayerStorage.dat")).unwrap();
        fs::write(old.join("00000001/PlayerStorage.dat/PlayerStorage.dat"), "older level").unwrap();
        let listed = case.store.list();
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].kind, listed[0].complete), (Some(BackupKind::BeforeReset), false));
        assert_eq!(listed[0].created_ms, Some(1_729_000_000_000));
        case.store.restore(&case.save, &listed[0].id).unwrap();
        let expected: Vec<_> = example_files("old", true)
            .into_iter()
            .filter(|(path, _)| !path.starts_with(save_files::CONTENT))
            .chain([(format!("{}/00000001/PlayerStorage.dat/PlayerStorage.dat", save_files::CONTENT), "older level".to_owned())])
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_iter()
            .collect();
        assert_eq!(case.player_files(), expected);
        assert_eq!(case.kinds(), [Some(BackupKind::BeforeReplace), Some(BackupKind::BeforeReset)]);
    }

    #[test]
    fn an_older_launchers_copy_of_the_profiles_goes_back_to_the_profiles() {
        let case = Case::new("old-backup-profiles", false);
        let old = case.root.join("app/backups/backup_1729000000_manual/profile/Marcus");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("63E83FFF"), "older chapters").unwrap();
        case.store.restore(&case.save, "backup_1729000000_manual").unwrap();
        assert_eq!(fs::read_to_string(case.save.join("4D5308AB/profile/Marcus/63E83FFF")).unwrap(), "older chapters");
        assert!(!case.save.join("4D5308AB/profile/Anya Test").exists());
        let level = case.save.join(save_files::CONTENT).join("00000001/PlayerStorage.dat/PlayerStorage.dat");
        assert_eq!(fs::read_to_string(level).unwrap(), "old level");
    }

    /// A backup of `kind` made `days` ago, with nothing in it but its description.
    fn pretend(store: &Store, kind: &str, days: u64, now: u64) -> String {
        let created_ms = now - days * 24 * 60 * 60 * 1000;
        let id = format!("backup_{created_ms}_{kind}");
        fs::create_dir_all(store.folder.join(&id)).unwrap();
        let text = format!(r#"{{"format":1,"createdMs":{created_ms},"kind":"{kind}","version":"1","files":[]}}"#);
        fs::write(store.folder.join(&id).join(DESCRIPTION), text).unwrap();
        id
    }

    #[test]
    fn the_ten_kept_are_the_players_and_the_others_stay_a_month() {
        let root = TempFolder::new("retention");
        let store = Store::new(&root);
        let now = now_ms();
        let manual: Vec<_> = (1..=12).map(|days| pretend(&store, "manual", days, now)).collect();
        let recent: Vec<_> = (1..=14).map(|days| pretend(&store, "beforeReplace", days, now)).collect();
        let later = pretend(&store, "aKindOfALaterLauncher", 400, now);
        let old = store.old.join("backup_1500000000_manual");
        fs::create_dir_all(&old).unwrap();
        store.prune(now);
        let ids: HashSet<String> = store.list().into_iter().map(|backup| backup.id).collect();
        assert!(manual[..10].iter().all(|id| ids.contains(id)) && manual[10..].iter().all(|id| !ids.contains(id)));
        assert!(recent.iter().all(|id| ids.contains(id)), "more than ten, all of this month");
        assert!(ids.contains(&later) && old.is_dir());

        // Past the month, only the ten newest.
        store.prune(now + 40 * 24 * 60 * 60 * 1000);
        let ids: HashSet<String> = store.list().into_iter().map(|backup| backup.id).collect();
        assert!(recent[..10].iter().all(|id| ids.contains(id)) && recent[10..].iter().all(|id| !ids.contains(id)));
        assert!(ids.contains(&later));
        assert_eq!(manual.iter().filter(|id| ids.contains(*id)).count(), 10);
    }

    #[test]
    fn two_backups_in_the_same_moment_are_two() {
        let case = Case::new("same-moment", true);
        let made: HashSet<_> =
            (0..5).map(|_| case.store.create(&case.save, BackupKind::BeforeReplace).unwrap().unwrap().id).collect();
        assert_eq!(made.len(), 5);
        assert_eq!(case.store.list().len(), 5);
    }
}
