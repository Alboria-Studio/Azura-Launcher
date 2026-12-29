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
//!
//! What was played in the save and may be nowhere else (`save_files::list_played`) is in `played/` of the
//! backups made before it goes too: all of it before a reset and before a move puts another save there, and
//! the records of Horde and Beast before a restore that replaces them. Restoring one puts back what does not
//! take the place of anything still to be sent (`save_files::played_to_put_back`).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Deserializer, Serialize};

use crate::save_accounts::{Active, Owner, PLAYERS, Save};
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
/// What was played in the save, beside its files.
const PLAYED: &str = "played";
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
    /// A save before the account's progress starts from it or takes its place. Never removed.
    BeforeAccount,
}

impl BackupKind {
    const ALL: [BackupKind; 6] = [
        BackupKind::Manual,
        BackupKind::BeforeRepair,
        BackupKind::BeforeReset,
        BackupKind::BeforeMove,
        BackupKind::BeforeReplace,
        BackupKind::BeforeAccount,
    ];

    fn tag(self) -> &'static str {
        match self {
            BackupKind::Manual => "manual",
            BackupKind::BeforeRepair => "auto_before_repair",
            BackupKind::BeforeReset => "auto_before_reset",
            BackupKind::BeforeMove => "auto_before_move",
            BackupKind::BeforeReplace => "auto_before_replace",
            BackupKind::BeforeAccount => "auto_before_account",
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
    owner: Option<u64>,
    /// Where the save is in the saves folder: `players/<n>`, or nothing for the first one.
    #[serde(default)]
    save: String,
    files: Vec<StoredFile>,
    /// What was played in the save, in `played/`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    played: Vec<StoredFile>,
}

fn known_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<BackupKind>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

/// The save a backup is of, or that asks for its backups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub folder: PathBuf,
    /// The account it belongs to, when it has one.
    pub owner: Option<u64>,
}

impl Place {
    /// The save `folder` when nobody owns it.
    #[cfg(test)]
    pub fn unowned(folder: &Path) -> Self {
        Self { folder: folder.to_path_buf(), owner: None }
    }

    /// `players/<n>`, or nothing for the save in the saves folder itself.
    fn name(&self) -> String {
        let named = |path: Option<&Path>| Some(path?.file_name()?.to_str()?.to_owned());
        match (named(self.folder.parent()), named(Some(&self.folder))) {
            (Some(parent), Some(number)) if parent == PLAYERS && number.parse::<u32>().is_ok() => format!("{PLAYERS}/{number}"),
            _ => String::new(),
        }
    }

    /// Whether a backup made of the save named `save`, then of the account `owner`, is this save's.
    /// One of an account is that account's wherever its save is; one made while nobody owned the save
    /// stays with the save, also once an account has it.
    fn has(&self, owner: Option<u64>, save: &str) -> bool {
        match owner {
            Some(owner) => self.owner == Some(owner),
            None => save == self.name(),
        }
    }
}

/// The account in `owner`, when it says one.
fn account_of(owner: Owner) -> Option<u64> {
    match owner {
        Owner::Account { id, .. } => Some(id),
        Owner::Nobody | Owner::Left | Owner::Unknown => None,
    }
}

impl From<&Save> for Place {
    fn from(save: &Save) -> Self {
        Self { folder: save.folder.clone(), owner: account_of(save.owner) }
    }
}

impl From<&Active> for Place {
    fn from(active: &Active) -> Self {
        // A new save is the player's from the start: `save_accounts::ensure` says so in it.
        Self { folder: active.folder.clone(), owner: account_of(active.owner).or(active.player) }
    }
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

    /// The backups of the save `place`, newest first; those of other accounts are left out. The first
    /// save's include those whose description cannot be read, without a kind, and those of launchers
    /// up to 0.8.1, which had no other save. One of a save with no files, only with what was played in
    /// it, is left out: there is nothing in it to put back.
    pub fn list(&self, place: &Place) -> Vec<BackupInfo> {
        let first = place.name().is_empty();
        let mut all: Vec<BackupInfo> = folders_in(&self.folder)
            .into_iter()
            .map(|(id, path)| (read_description(&path).ok(), id, path))
            .filter(|(described, ..)| described.as_ref().map_or(first, |d| place.has(d.owner, &d.save)))
            .filter(|(described, ..)| described.as_ref().is_none_or(|d| !d.files.is_empty() || d.played.is_empty()))
            .map(|(described, id, path)| BackupInfo {
                created_ms: described.as_ref().map(|d| d.created_ms),
                kind: described.as_ref().and_then(|d| d.kind),
                size_bytes: dir_size(&path.join(FILES)),
                complete: true,
                id,
            })
            .collect();
        let known: HashSet<String> = all.iter().map(|backup| backup.id.clone()).collect();
        let old = folders_in(&self.old).into_iter().filter(|(id, _)| first && !known.contains(id));
        all.extend(old.map(|(id, path)| old_info(id, &path)));
        all.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.id.cmp(&a.id)));
        all
    }

    /// Copies every file of the save `place` into a new backup; `None` when the save has none to put
    /// back. An error leaves no backup, and whatever it was made for must not go on. Before a reset, and before
    /// a move puts another save there, what was played in it is copied too.
    pub fn create(&self, place: &Place, kind: BackupKind) -> Result<Option<BackupInfo>, SavesError> {
        save_files::recover(&place.folder).map_err(|error| SavesError::BackupFailed(error.to_string()))?;
        self.copy(place, kind, self.all_played(place, kind)?)
    }

    /// What was played in the save `place`, for a backup of the kind `kind`: nothing when it stays there.
    fn all_played(&self, place: &Place, kind: BackupKind) -> Result<Vec<String>, SavesError> {
        if !matches!(kind, BackupKind::BeforeReset | BackupKind::BeforeReplace) {
            return Ok(Vec::new());
        }
        save_files::list_played(&place.folder).map_err(|error| SavesError::BackupFailed(error.to_string()))
    }

    /// `create` for a save known to be whole, with a replacement staged in it or not, with these files of what
    /// was `played` in it.
    fn copy(&self, place: &Place, kind: BackupKind, played: Vec<String>) -> Result<Option<BackupInfo>, SavesError> {
        let save = place.folder.as_path();
        let failed = |error: io::Error| SavesError::BackupFailed(error.to_string());
        let paths = save_files::list(save).map_err(failed)?;
        if paths.is_empty() && played.is_empty() {
            return Ok(None);
        }
        let mut random = [0u8; 4];
        SystemRandom::new().fill(&mut random).map_err(|_| failed(io::Error::other("no random numbers from the system")))?;
        let created_ms = now_ms();
        let id = format!("backup_{created_ms}_{}_{:08x}", kind.tag(), u32::from_be_bytes(random));
        self.remove_unfinished();
        let unfinished = self.folder.join(format!("{UNFINISHED}{id}"));
        let made = save_files::copy_out(save, &paths, &unfinished.join(FILES)).and_then(|files| {
            let played = save_files::copy_out(save, &played, &unfinished.join(PLAYED))?;
            let size_bytes = files.iter().map(|file| file.size).sum();
            let version = env!("CARGO_PKG_VERSION").to_owned();
            let (owner, save) = (place.owner, place.name());
            let description = Description { format: FORMAT, created_ms, kind: Some(kind), version, owner, save, files, played };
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
        self.prune(place, created_ms);
        if paths.is_empty() {
            return Ok(None);
        }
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

    /// Removes the oldest backups of `place` beyond those kept. Those of launchers up to 0.8.1, and those this
    /// launcher cannot tell the kind of, stay.
    fn prune(&self, place: &Place, now: u64) {
        let ours = || self.list(place).into_iter().filter(|backup| backup.complete);
        let manual = ours().filter(|backup| backup.kind == Some(BackupKind::Manual)).skip(MAX_BACKUPS);
        let automatic = ours()
            .filter(|backup| backup.kind.is_some_and(|kind| !matches!(kind, BackupKind::Manual | BackupKind::BeforeAccount)))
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

    /// The files of the backup `id` to put in `save`, and what they replace in it.
    fn contents(&self, id: &str, save: &Path) -> Result<(Vec<Source>, Scope), SavesError> {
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
            let source = |folder: &Path, file: StoredFile| Source {
                file: save_files::within(folder, &file.path),
                path: file.path.clone(),
                expected: Some(file),
            };
            let played = save_files::played_to_put_back(save, description.played)?;
            let sources = description.files.into_iter().map(|file| source(&files, file));
            return Ok((sources.chain(played.into_iter().map(|file| source(&new.join(PLAYED), file))).collect(), Scope::Whole));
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

    /// Puts the backup `id`, one of those listed for `place`, in the place of that save. The backup is checked and copied beside the save
    /// first, then the save itself is backed up, and only then do they change places.
    pub fn restore(&self, place: &Place, id: &str) -> Result<(), SavesError> {
        if !self.list(place).iter().any(|backup| backup.id == id) {
            return Err(SavesError::BackupMissing(id.to_owned()));
        }
        let (sources, scope) = self.contents(id, &place.folder)?;
        let staged = save_files::stage(&place.folder, &sources, scope).map_err(|error| match error {
            StageError::Damaged(detail) => SavesError::BackupDamaged(detail),
            StageError::Io(error) => error.into(),
        })?;
        // Only the records are replaced: the rest of what was played stays where it is.
        let replaces = staged.brings(save_files::RECORDS) && save_files::within(&place.folder, save_files::RECORDS).exists();
        let played = replaces.then(|| save_files::RECORDS.to_owned()).into_iter().collect();
        self.copy(place, BackupKind::BeforeReplace, played)?;
        Ok(staged.commit()?)
    }

    /// Erases every file of the save `place` and what was played in it, after backing it all up.
    pub fn reset(&self, place: &Place) -> Result<(), SavesError> {
        self.empty_after(place, BackupKind::BeforeReset, Scope::Reset)
    }

    /// Empties the `scope` of the save `place`, after a whole backup of the kind `kind`.
    pub fn empty_after(&self, place: &Place, kind: BackupKind, scope: Scope) -> Result<(), SavesError> {
        let staged = nothing_for(place, scope)?;
        self.copy(place, kind, self.all_played(place, kind)?)?;
        Ok(staged.commit()?)
    }

    /// Empties the `scope` of the save `place`, whose backup was made already.
    pub fn empty(&self, place: &Place, scope: Scope) -> Result<(), SavesError> {
        Ok(nothing_for(place, scope)?.commit()?)
    }
}

/// A replacement of the `scope` of the save `place` by no files.
fn nothing_for(place: &Place, scope: Scope) -> Result<save_files::Staged, SavesError> {
    save_files::stage(&place.folder, &[], scope).map_err(|error| match error {
        StageError::Damaged(detail) => SavesError::Io(detail),
        StageError::Io(error) => error.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_files::disk::faults::{self, Fault};
    use crate::test_support::{EXAMPLE_KEY, TempFolder, example_files, example_save, files_in};

    /// What goes whenever the files are replaced.
    const ABOUT_THE_FILES: [&str; 3] = ["azura-save/started.json", "azura-save/agreed.json", "azura-save/answered.json"];
    /// What only a reset removes.
    const PLAYED_FILES: [&str; 5] = [
        "azura-save/kept-progress/1700000000000-1/store",
        "azura-save/kept-progress/whole/1700000000000/azura-save/records.json",
        "azura-save/records.json",
        "azura-save/sends/1000/1.json",
        "azura-save/sends/payments.json",
    ];

    fn played_files(mark: &str) -> Vec<(String, String)> {
        PLAYED_FILES.iter().map(|path| ((*path).to_owned(), format!("{mark} {path}"))).collect()
    }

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

        fn place(&self) -> Place {
            Place::unowned(&self.save)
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

        /// Puts beside the save what the runtime keeps of the account's progress, marked `mark`.
        fn add_played(&self, mark: &str) {
            for path in ABOUT_THE_FILES.into_iter().chain(PLAYED_FILES) {
                let file = self.save.join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, format!("{mark} {path}")).unwrap();
            }
        }

        /// Which of `paths` are in the save.
        fn there<'a>(&self, paths: &[&'a str]) -> Vec<&'a str> {
            paths.iter().copied().filter(|path| self.save.join(path).exists()).collect()
        }

        /// What was played in the save, as it is now.
        fn played_files(&self) -> Vec<(String, String)> {
            let mut files = files_in(&self.save);
            files.retain(|(path, _)| ["sends/", "kept-progress/", "records.json"].iter().any(|unit| path.starts_with(&format!("azura-save/{unit}"))));
            files
        }

        /// What the backups made hold of what was played, one after another, those out of the list too.
        fn played_copies(&self) -> Vec<Vec<(String, String)>> {
            let copies = folders_in(&self.store.folder).into_iter().map(|(_, path)| files_in(&path.join(PLAYED)));
            copies.filter(|files| !files.is_empty()).collect()
        }

        fn kinds(&self) -> Vec<Option<BackupKind>> {
            self.store.list(&self.place()).into_iter().map(|backup| backup.kind).collect()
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
            let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
            assert_eq!(case.files_of(&made), example_files("old", by_seat));
            assert_eq!(files_in(&case.save), before, "a backup changes nothing");
            assert_eq!((made.kind, made.complete), (Some(BackupKind::Manual), true));
            assert_eq!(case.store.list(&case.place()), [made.clone()]);
            assert_eq!(made.size_bytes, example_files("old", by_seat).iter().map(|(_, text)| text.len() as u64).sum::<u64>());
        }
    }

    #[test]
    fn the_identity_is_in_no_copy() {
        let case = Case::new("backup-identity", true);
        let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
        case.play(true);
        case.store.restore(&case.place(), &made.id).unwrap();
        case.store.reset(&case.place()).unwrap();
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
            let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
            case.play(true);
            let (played, others) = (case.player_files(), case.other_files());
            case.store.restore(&case.place(), &made.id).unwrap();
            assert_eq!(case.player_files(), example_files("old", by_seat));
            assert_eq!(case.other_files(), others, "nothing else in the folder changes");
            // What the runtime knew of the replaced files goes with them.
            assert!(!case.save.join("azura-save/checks.toml").exists() && !case.save.join("azura-save/good").exists());
            assert!(!case.save.join("azura-save/swap").exists());
            let kept = case.store.list(&case.place()).into_iter().find(|backup| backup.kind == Some(BackupKind::BeforeReplace)).unwrap();
            assert_eq!(case.files_of(&kept), played);
        }
    }

    #[test]
    fn a_reset_leaves_nothing_of_the_save_and_a_copy_of_all_of_it() {
        let case = Case::new("reset", true);
        let others = case.other_files();
        case.store.reset(&case.place()).unwrap();
        assert_eq!(case.player_files(), []);
        assert_eq!(case.other_files(), others);
        assert!(!case.save.join("azura-save/good").exists());
        let kept = case.store.list(&case.place());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].kind, Some(BackupKind::BeforeReset));
        assert_eq!(case.files_of(&kept[0]), example_files("old", true));
        // It can be put back, and a save with nothing in it needs no copy.
        case.store.reset(&case.place()).unwrap();
        assert_eq!(case.store.list(&case.place()).len(), 1);
        case.store.restore(&case.place(), &kept[0].id).unwrap();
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

    /// Puts beside the save the lock file of the game and the values that its start sent.
    fn add_game_files(case: &Case) {
        fs::write(case.save.join("azura-save/in-use.lock"), "").unwrap();
        case.add_played("old");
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
        // The lock file never leaves its place, and the values that were sent go with their files.
        assert!(case.save.join("azura-save/in-use.lock").is_file(), "{at}");
        assert_eq!(case.there(&ABOUT_THE_FILES), if now == before { ABOUT_THE_FILES.to_vec() } else { Vec::new() }, "{at}");
        // What was played is in the save, or in a whole copy.
        let there = case.there(&PLAYED_FILES);
        assert!(there == PLAYED_FILES || (there.is_empty() && case.played_copies().contains(&played_files("old"))), "{at}: {there:?}");
        // Whatever left its place has a whole copy.
        if now == after {
            let copies: Vec<_> = case.store.list(&case.place()).iter().map(|backup| case.files_of(backup)).collect();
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
                add_game_files(case);
                let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
                case.play(true);
                made.id
            },
            |case, id| case.store.restore(&case.place(), id),
            |case, result, at| check_whole(case, result, &played, &example_files("old", true), at),
        );
    }

    #[test]
    fn a_reset_that_fails_or_is_cut_at_any_step_leaves_one_whole_save() {
        at_every_step(
            "reset-faults",
            |case| {
                add_game_files(case);
                String::new()
            },
            |case, _| case.store.reset(&case.place()),
            |case, result, at| check_whole(case, result, &example_files("old", true), &[], at),
        );
    }

    #[test]
    fn a_save_held_by_a_game_is_not_reset_nor_restored() {
        let case = Case::new("held", true);
        let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
        case.play(true);
        add_game_files(&case);
        let game = fs::File::open(case.save.join("azura-save/in-use.lock")).unwrap();
        game.lock().unwrap();
        let before = case.player_files();
        assert!(matches!(case.store.reset(&case.place()), Err(SavesError::GameRunning(_))));
        assert!(matches!(case.store.restore(&case.place(), &made.id), Err(SavesError::GameRunning(_))));
        assert_eq!(case.player_files(), before);
        assert!(!case.save.join("azura-save/swap").exists());
        drop(game);
        case.store.restore(&case.place(), &made.id).unwrap();
        assert_eq!(case.player_files(), example_files("old", true));
        assert!(case.save.join("azura-save/in-use.lock").is_file());
    }

    #[test]
    fn a_backup_that_fails_or_is_cut_at_any_step_is_not_in_the_list() {
        at_every_step(
            "backup-faults",
            |_| String::new(),
            |case, _| case.store.create(&case.place(), BackupKind::Manual).map(|_| ()),
            |case, result, at| {
                assert!(matches!(result, Err(SavesError::BackupFailed(_))), "{at}: {result:?}");
                assert_eq!(case.store.list(&case.place()), [], "{at}");
                assert_eq!(case.player_files(), example_files("old", true), "{at}");
                // The next one works, and clears what the cut left behind.
                case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
                assert_eq!(fs::read_dir(&case.store.folder).unwrap().count(), 1, "{at}");
            },
        );
    }

    #[test]
    fn without_a_copy_nothing_is_replaced_or_erased() {
        let case = Case::new("no-copy", true);
        let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
        case.play(true);
        let before = files_in(&case.save);
        // The backups folder is a file, except for the backup being restored.
        let blocked = Store { folder: case.root.join("blocked"), old: case.root.join("old") };
        fs::create_dir_all(&blocked.old).unwrap();
        fs::write(&blocked.folder, "not a folder").unwrap();
        fs::create_dir_all(blocked.old.join("backup_1729000000_manual/00000001")).unwrap();
        fs::write(blocked.old.join("backup_1729000000_manual/00000001/x"), "old").unwrap();
        assert!(matches!(blocked.reset(&case.place()), Err(SavesError::BackupFailed(_))));
        assert!(matches!(blocked.restore(&case.place(), "backup_1729000000_manual"), Err(SavesError::BackupFailed(_))));
        assert_eq!(files_in(&case.save), before);
        assert_eq!(case.store.list(&case.place()), [made]);
    }

    #[test]
    fn a_file_kept_only_in_icloud_stops_a_reset() {
        let case = Case::new("icloud", true);
        let file = case.save.join("4D5308AB/player/1/63E83FFF");
        fs::rename(&file, file.with_file_name(".63E83FFF.icloud")).unwrap();
        let before = files_in(&case.save);
        assert!(matches!(case.store.reset(&case.place()), Err(SavesError::BackupFailed(_))));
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
            let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
            case.play(true);
            harm(&case.store.folder.join(&made.id));
            let before = files_in(&case.save);
            let result = case.store.restore(&case.place(), &made.id);
            assert!(matches!(result, Err(SavesError::BackupDamaged(_))), "{name}: {result:?}");
            assert_eq!(files_in(&case.save), before, "{name}");
            assert_eq!(case.store.list(&case.place()).len(), 1, "{name}: still listed, and no other copy made");
        }
    }

    #[test]
    fn only_a_backup_of_the_list_is_restored() {
        let case = Case::new("backup-ids", true);
        fs::create_dir_all(case.root.join("app/save-backups")).unwrap();
        fs::create_dir_all(case.root.join("elsewhere/files")).unwrap();
        for id in ["", ".", "..", "../elsewhere", "..\\elsewhere", "/tmp", "backup_1_manual", ".unfinished-x"] {
            assert!(matches!(case.store.restore(&case.place(), id), Err(SavesError::BackupMissing(_))), "{id}");
        }
        assert_eq!(case.player_files(), example_files("old", true));
    }

    #[test]
    fn a_backup_of_an_older_launcher_replaces_only_what_it_holds() {
        let case = Case::new("old-backup", true);
        let old = case.root.join("app/backups/backup_1729000000_auto_before_reset");
        fs::create_dir_all(old.join("00000001/PlayerStorage.dat")).unwrap();
        fs::write(old.join("00000001/PlayerStorage.dat/PlayerStorage.dat"), "older level").unwrap();
        let listed = case.store.list(&case.place());
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].kind, listed[0].complete), (Some(BackupKind::BeforeReset), false));
        assert_eq!(listed[0].created_ms, Some(1_729_000_000_000));
        case.store.restore(&case.place(), &listed[0].id).unwrap();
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
        case.store.restore(&case.place(), "backup_1729000000_manual").unwrap();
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
        let place = Place::unowned(&root.join("Saves"));
        let now = now_ms();
        let manual: Vec<_> = (1..=12).map(|days| pretend(&store, "manual", days, now)).collect();
        let recent: Vec<_> = (1..=14).map(|days| pretend(&store, "beforeReplace", days, now)).collect();
        let later = pretend(&store, "aKindOfALaterLauncher", 400, now);
        let account: Vec<_> = (1..=12).map(|days| pretend(&store, "beforeAccount", 100 + days, now)).collect();
        let old = store.old.join("backup_1500000000_manual");
        fs::create_dir_all(&old).unwrap();
        store.prune(&place, now);
        let ids: HashSet<String> = store.list(&place).into_iter().map(|backup| backup.id).collect();
        assert!(manual[..10].iter().all(|id| ids.contains(id)) && manual[10..].iter().all(|id| !ids.contains(id)));
        assert!(recent.iter().all(|id| ids.contains(id)), "more than ten, all of this month");
        assert!(ids.contains(&later) && old.is_dir());

        // Past the month, only the ten newest.
        store.prune(&place, now + 40 * 24 * 60 * 60 * 1000);
        let ids: HashSet<String> = store.list(&place).into_iter().map(|backup| backup.id).collect();
        assert!(recent[..10].iter().all(|id| ids.contains(id)) && recent[10..].iter().all(|id| !ids.contains(id)));
        assert!(ids.contains(&later) && account.iter().all(|id| ids.contains(id)));
        assert_eq!(manual.iter().filter(|id| ids.contains(*id)).count(), 10);
    }

    #[test]
    fn two_backups_in_the_same_moment_are_two() {
        let case = Case::new("same-moment", true);
        let made: HashSet<_> =
            (0..5).map(|_| case.store.create(&case.place(), BackupKind::BeforeReplace).unwrap().unwrap().id).collect();
        assert_eq!(made.len(), 5);
        assert_eq!(case.store.list(&case.place()).len(), 5);
    }

    #[test]
    fn each_save_has_its_own_backups() {
        let case = Case::new("backups-by-owner", true);
        let other = case.save.join("players/2");
        example_save(&other, "another", true);
        fs::create_dir_all(case.root.join("app/backups/backup_1729000000_manual/00000001")).unwrap();
        let place = |folder: &Path, owner| Place { folder: folder.to_path_buf(), owner };
        let ids = |place: &Place| {
            let mut ids = case.store.list(place).into_iter().map(|backup| backup.id).collect::<Vec<_>>();
            ids.sort();
            ids
        };
        let make = |place: &Place| case.store.create(place, BackupKind::Manual).unwrap().unwrap().id;
        let sorted = |ids: &[&String]| {
            let mut ids = ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
            ids.sort();
            ids
        };

        let unowned = make(&place(&case.save, None));
        let anya = make(&place(&case.save, Some(42)));
        let baird = make(&place(&other, Some(77)));
        let old = "backup_1729000000_manual".to_owned();
        // An account keeps those from before it had the save, and the older launchers'.
        assert_eq!(ids(&place(&case.save, Some(42))), sorted(&[&anya, &unowned, &old]));
        assert_eq!(ids(&place(&other, Some(77))), sorted(&[&baird]));
        // A save nobody owns sees no account's, and an account's follow it to another folder.
        assert_eq!(ids(&place(&case.save, None)), sorted(&[&unowned, &old]));
        assert_eq!(ids(&place(&case.save.join("players/3"), None)), sorted(&[]));
        assert_eq!(ids(&place(&case.save.join("players/3"), Some(42))), sorted(&[&anya]));

        // What is not listed is not restored either.
        let before = files_in(&case.save);
        for (place, id) in [(place(&other, Some(77)), &anya), (place(&other, Some(77)), &old), (place(&case.save, Some(42)), &baird)] {
            assert_eq!(case.store.restore(&place, id), Err(SavesError::BackupMissing(id.clone())));
        }
        assert_eq!(files_in(&case.save), before);

        // Nor do one player's backups push out another's.
        for _ in 0..MAX_BACKUPS + 2 {
            make(&place(&other, Some(77)));
        }
        assert_eq!(ids(&place(&other, Some(77))).len(), MAX_BACKUPS);
        assert_eq!(ids(&place(&case.save, Some(42))).len(), 3);
    }

    #[test]
    fn another_players_save_is_in_no_copy_and_is_not_touched() {
        let case = Case::new("backup-players", true);
        let other = case.save.join("players/2");
        example_save(&other, "another", true);
        let before = files_in(&other);
        let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
        case.store.reset(&case.place()).unwrap();
        case.store.restore(&case.place(), &made.id).unwrap();
        assert_eq!(files_in(&other), before);
        for (path, text) in files_in(&case.root.join("app")) {
            assert!(!text.contains("another"), "{path}");
        }
    }

    #[test]
    fn a_restore_forgets_what_is_about_the_old_files_and_keeps_what_was_played() {
        let case = Case::new("restore-played", true);
        let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
        assert!(case.played_copies().is_empty());
        case.play(true);
        case.add_played("old");
        case.store.restore(&case.place(), &made.id).unwrap();
        assert_eq!((case.there(&ABOUT_THE_FILES), case.there(&PLAYED_FILES)), (Vec::new(), PLAYED_FILES.to_vec()));
        // As does the account's progress taking the save's place.
        case.add_played("old");
        case.store.empty_after(&case.place(), BackupKind::BeforeAccount, Scope::Progress).unwrap();
        assert_eq!((case.there(&ABOUT_THE_FILES), case.there(&PLAYED_FILES)), (Vec::new(), PLAYED_FILES.to_vec()));
    }

    #[test]
    fn a_reset_removes_what_was_played_once_it_has_a_copy() {
        let case = Case::new("reset-played", true);
        case.add_played("old");
        case.store.reset(&case.place()).unwrap();
        assert_eq!((case.there(&ABOUT_THE_FILES), case.there(&PLAYED_FILES)), (Vec::new(), Vec::new()));
        assert_eq!(case.played_copies(), [played_files("old")]);
        // Restoring that backup puts back the save and what was played in it.
        let kept = case.store.list(&case.place());
        assert_eq!((kept.len(), case.files_of(&kept[0])), (1, example_files("old", true)));
        case.store.restore(&case.place(), &kept[0].id).unwrap();
        assert_eq!((case.player_files(), case.played_files()), (example_files("old", true), played_files("old")));
        assert!(case.there(&ABOUT_THE_FILES).is_empty());
    }

    #[test]
    fn a_restore_brings_its_records_and_no_older_sends_over_those_there_are() {
        let case = Case::new("restore-played-since", true);
        case.add_played("old");
        case.store.reset(&case.place()).unwrap();
        let reset = case.store.list(&case.place()).remove(0);
        // Played since: a send of another generation, other records and a kept copy of the same name.
        let since = [PLAYED_FILES[0], "azura-save/records.json", "azura-save/sends/2000/1.json"];
        for path in since {
            fs::create_dir_all(case.save.join(path).parent().unwrap()).unwrap();
            fs::write(case.save.join(path), "since").unwrap();
        }
        case.store.restore(&case.place(), &reset.id).unwrap();
        let mut expected = played_files("old");
        expected[0].1 = "since".into();
        expected.insert(4, ("azura-save/sends/2000/1.json".into(), "since".into()));
        assert_eq!((case.player_files(), case.played_files()), (example_files("old", true), expected));
        // The records there were are in the copy made before, and nothing that stayed is.
        assert!(case.played_copies().contains(&vec![("azura-save/records.json".to_owned(), "since".to_owned())]));

        // Of a generation that the save has sends of, nothing goes back, nor payments that may be in them.
        case.store.reset(&case.place()).unwrap();
        let state = "azura-save/sends/1000/state.json";
        fs::create_dir_all(case.save.join(state).parent().unwrap()).unwrap();
        fs::write(case.save.join(state), "since").unwrap();
        case.store.restore(&case.place(), &reset.id).unwrap();
        let mut expected = played_files("old")[..3].to_vec();
        expected.push((state.into(), "since".into()));
        assert_eq!(case.played_files(), expected);
    }

    #[test]
    fn a_restore_leaves_the_records_that_have_matches_to_send() {
        let entry = serde_json::json!({ "id": "i", "mode": "horde", "map": "m", "difficulty": "d", "wave": 3, "score": 9 });
        let none = serde_json::Value::Null;
        let empty = serde_json::json!([]);
        for (waiting, playing, stays) in [(serde_json::json!([entry]), &none, true), (empty.clone(), &entry, true), (empty, &none, false)] {
            let case = Case::new("restore-records", true);
            case.add_played("old");
            case.store.reset(&case.place()).unwrap();
            let reset = case.store.list(&case.place()).remove(0);
            let records = case.save.join("azura-save/records.json");
            let now = serde_json::json!({ "format": 1, "for": "2000", "best": { "horde": {}, "beast": {} }, "waiting": waiting, "match": playing });
            save_files::write_kept(&records, &now);
            let present = fs::read_to_string(&records).unwrap();
            case.store.restore(&case.place(), &reset.id).unwrap();
            let expected = if stays { present.clone() } else { "old azura-save/records.json".to_owned() };
            assert_eq!((fs::read_to_string(&records).unwrap(), case.player_files()), (expected, example_files("old", true)));
            // What was replaced has a copy.
            let copied = case.played_copies().contains(&vec![("azura-save/records.json".to_owned(), present)]);
            assert_eq!(copied, !stays);
        }
    }

    #[test]
    fn a_restore_does_not_need_to_read_what_it_leaves_there() {
        let case = Case::new("restore-unread", true);
        let made = case.store.create(&case.place(), BackupKind::Manual).unwrap().unwrap();
        case.add_played("now");
        // It cannot be read, so a reset, which would remove it, does not go on.
        fs::write(case.save.join("azura-save/kept-progress/.store.icloud"), "").unwrap();
        assert!(matches!(case.store.reset(&case.place()), Err(SavesError::BackupFailed(_))));
        let before = case.played_files();
        case.play(true);
        case.store.restore(&case.place(), &made.id).unwrap();
        assert_eq!((case.player_files(), case.played_files()), (example_files("old", true), before));
        assert!(case.played_copies().is_empty());
    }

    #[test]
    fn a_restore_of_what_was_played_that_fails_or_is_cut_leaves_all_or_none() {
        at_every_step(
            "restore-played-faults",
            |case| {
                fs::write(case.save.join("azura-save/in-use.lock"), "").unwrap();
                case.add_played("old");
                case.store.reset(&case.place()).unwrap();
                case.store.list(&case.place()).remove(0).id
            },
            |case, id| case.store.restore(&case.place(), id),
            |case, result, at| {
                save_files::recover(&case.save).unwrap();
                let now = (case.player_files(), case.played_files());
                let whole = (example_files("old", true), played_files("old"));
                assert!(now == whole || (now == (Vec::new(), Vec::new()) && result.is_err()), "{at}: {result:?} {now:?}");
                assert!(case.played_copies().contains(&played_files("old")), "{at}");
            },
        );
    }

    #[test]
    fn a_damaged_or_foreign_file_of_what_was_played_stops_the_restore() {
        for (path, text) in [("azura-save/records.json", Some("other")), ("azura-save/records.json", None), ("", None)] {
            let case = Case::new("restore-played-damaged", true);
            case.add_played("old");
            case.store.reset(&case.place()).unwrap();
            let id = case.store.list(&case.place()).remove(0).id;
            let folder = case.store.folder.join(&id);
            match (path, text) {
                ("", _) => {
                    let description = fs::read_to_string(folder.join(DESCRIPTION)).unwrap();
                    let (own, foreign) = ("\"azura-save/records.json\"", "\"azura-save/save.toml\"");
                    assert_eq!(description.matches(own).count(), 1);
                    // Whole, so that only its place is wrong.
                    let foreign = description.replace(own, foreign);
                    fs::write(folder.join(DESCRIPTION), foreign).unwrap();
                    let played = folder.join(PLAYED).join("azura-save");
                    fs::rename(played.join("records.json"), played.join("save.toml")).unwrap();
                    fs::remove_file(case.save.join("azura-save/save.toml")).unwrap();
                }
                (path, Some(text)) => fs::write(folder.join(PLAYED).join(path), text).unwrap(),
                (path, None) => fs::remove_file(folder.join(PLAYED).join(path)).unwrap(),
            }
            let Err(SavesError::BackupDamaged(why)) = case.store.restore(&case.place(), &id) else { panic!("{path} {text:?}") };
            assert_eq!(why.contains("azura-save/save.toml is not a file of a save"), path.is_empty(), "{why}");
            assert!(!case.save.join("azura-save/save.toml").exists() || !path.is_empty());
            assert!(case.player_files().is_empty() && case.played_files().is_empty());
        }
    }

    #[test]
    fn no_backup_has_the_installations_private_key() {
        let case = Case::new("played-key", true);
        case.add_played("old");
        // Even were a copy of the identity among what was played, at any depth.
        let key = fs::read(case.save.join("identity.toml")).unwrap();
        for path in ["sends/identity.toml", "sends/1000/identity.toml.tmp", "kept-progress/whole/1700000000000/Identity.TOML.bad"] {
            fs::write(case.save.join("azura-save").join(path), &key).unwrap();
        }
        case.store.reset(&case.place()).unwrap();
        example_save(&case.save, "new", true);
        case.add_played("new");
        case.store.create(&case.place(), BackupKind::BeforeReplace).unwrap().unwrap();
        let copied = files_in(&case.store.folder);
        assert_eq!(case.played_copies().len(), 2);
        for (path, text) in &copied {
            assert!(!path.to_lowercase().contains("identity") && !text.contains(EXAMPLE_KEY) && !text.contains("key_seed"), "{path}");
        }
        // The installation keeps its own.
        assert_eq!(fs::read(case.save.join("identity.toml")).unwrap(), key);
    }

    #[test]
    fn what_was_played_is_copied_also_when_the_save_has_no_files() {
        let case = Case::new("reset-only-played", true);
        case.store.reset(&case.place()).unwrap();
        case.add_played("later");
        case.store.reset(&case.place()).unwrap();
        assert!(case.there(&PLAYED_FILES).is_empty());
        assert_eq!(case.played_copies(), [played_files("later")]);
        // There is nothing in it to put back, so it is not offered.
        assert_eq!(case.kinds(), [Some(BackupKind::BeforeReset)]);
        assert!(case.store.create(&case.place(), BackupKind::BeforeReset).unwrap().is_none());
    }

    #[test]
    fn a_reset_that_cannot_copy_what_was_played_removes_nothing() {
        let case = Case::new("reset-played-blocked", true);
        case.add_played("old");
        // Something that cannot be read as the file it should be.
        fs::write(case.save.join("azura-save/sends/.1.json.icloud"), "").unwrap();
        let before = files_in(&case.save);
        assert!(matches!(case.store.reset(&case.place()), Err(SavesError::BackupFailed(_))));
        assert_eq!(files_in(&case.save), before);
    }
}
