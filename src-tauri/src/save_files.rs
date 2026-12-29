//! What belongs to one save, and replacing all of it in one go.
//!
//! A save is a folder: the saves folder itself, or one of its own beside it, with the same inside.
//! Only the files listed here are the player's progress. Everything else in the folder is common to
//! the computer (downloadable content, the cache) or private (`identity.toml`, whose key must never
//! be copied), so backups, restores and resets work from this list and touch nothing else:
//!
//! - `4D5308AB/player/<seat>/` and `4D5308AB/profile/<gamertag>/`: finished chapters, unlocks and
//!   options, by seat, and by gamertag as runtimes up to 0.8.1 have them;
//! - `B13EBABEBABEBABE/4D5308AB/`: level, medals and campaign checkpoints, with their headers;
//! - `achievements/4D5308AB.toml` and `achievements/4D5308AB-*.txt`: achievements, and the counts
//!   the downloadable packs keep;
//! - `finds/4D5308AB.toml`: what the player has found.
//!
//! Beside them, `azura-save` holds what the runtime and the launcher keep about the save: about its
//! files as they are now (ABOUT_THE_OLD_FILES), which goes whenever they are replaced, and about what
//! was played in it (OF_WHAT_WAS_PLAYED), which goes only with a reset.
//!
//! Replacing swaps those files for others (a backup's, or none for a reset). The new ones are first
//! copied whole into `azura-save/swap/new` (`stage`); then `swap.json` is written, and only then does
//! each folder or file change places, the old one going to `azura-save/swap/old` (`Staged::commit`).
//! A failure puts the old ones back. When the launcher itself is cut, `recover` finishes or undoes
//! the swap from `swap.json`: the save ends wholly the old one or wholly the new one.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Level, medals and checkpoints.
pub const CONTENT: &str = "B13EBABEBABEBABE/4D5308AB";
/// The profiles by gamertag.
pub const PROFILES: &str = "4D5308AB/profile";
/// The folders of a save whose whole content is the player's.
const FOLDERS: [&str; 3] = ["4D5308AB/player", PROFILES, CONTENT];
/// Folders with files of other things too: only those `is_listed_file` accepts are the save's.
const FILE_FOLDERS: [&str; 2] = ["achievements", "finds"];
/// The runtime's and the launcher's own folder in a save.
pub const OWN_FOLDER: &str = "azura-save";
/// The runtime's record of the files as it last closed them, and its good copies of them. They are
/// about the replaced files: with them, the runtime could take the new ones for damaged and put the
/// old ones back, so they go too. The runtime makes them again. The values that the start of the
/// account's progress sent (`save_accounts::BASE_FILE`) are about them as well, and so are the values
/// up to which the runtime has counted what was earned (`agreed.json`): beside other files, what those
/// hold would look like newly earned progress. The service's answer (`save_accounts::ANSWER_FILE`) is
/// asked for again at each start.
const ABOUT_THE_OLD_FILES: [&str; 5] = [
    "azura-save/checks.toml",
    "azura-save/good",
    "azura-save/started.json",
    "azura-save/agreed.json",
    "azura-save/answered.json",
];
/// What was played in the save and may be nowhere else: what was earned and waits to be sent, the
/// copies the runtime made of files that lost progress, and the records of Horde and Beast. They stay
/// when the files are replaced; the runtime tells by itself those of another progress. Only a reset
/// (`Scope::Reset`) removes them, and the backup made before it holds them.
const OF_WHAT_WAS_PLAYED: [&str; 3] = [SENDS, "azura-save/kept-progress", RECORDS];
/// The records of Horde and Beast.
pub const RECORDS: &str = "azura-save/records.json";
/// What was sent and what waits to be, in a folder for each generation of the account's progress. The files of
/// one number each other, so they are only ever put back all together.
const SENDS: &str = "azura-save/sends";
/// The empty file a game holds a lock on while it runs on the save. It never leaves its place: a file
/// put there instead would not have the lock.
const LOCK_FILE: &str = "azura-save/in-use.lock";
/// How long that lock has to stay taken to say that a game runs. On Linux a program that the launcher starts
/// has, for an instant, a copy of every file open in it, and a lock lasts until its last copy is closed: one
/// that the launcher let go in that instant still looks taken.
const LOCK_WAIT: Duration = Duration::from_millis(300);
/// The folder of the player's finds, which go to the account on their own.
const FINDS: &str = "finds";
const SWAP: &str = "azura-save/swap";
const JOURNAL: &str = "swap.json";
const JOURNAL_FORMAT: u32 = 1;
/// How deep a save's folders may go. The game's go down three levels; a link that leads back to a
/// parent would never end.
const MAX_DEPTH: usize = 12;

/// Whether `name`, in one of FILE_FOLDERS, is the save's.
fn is_listed_file(folder: &str, name: &str) -> bool {
    name == "4D5308AB.toml" || (folder == "achievements" && name.starts_with("4D5308AB-") && name.ends_with(".txt"))
}

/// Whether `name` is the installation's identity or a copy of it (`identity.toml.bad`, `.tmp`).
fn is_identity(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("identity.toml")
}

/// Whether `path` (relative, with `/`) is a file a save may hold. A backup's list comes from a file
/// on the disk, so nothing in it may lead out of the save or to anything that is not listed.
pub fn is_save_file(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    if !is_plain(path) {
        return false;
    }
    FOLDERS.iter().any(|folder| is_inside(folder, path))
        || matches!(parts.as_slice(), [folder, name] if FILE_FOLDERS.contains(folder) && is_listed_file(folder, name))
}

/// Whether `path` (relative, with `/`) is a file that `list_played` may give.
fn is_played_file(path: &str) -> bool {
    is_plain(path) && OF_WHAT_WAS_PLAYED.iter().any(|unit| path == *unit || is_inside(unit, path))
}

/// Whether `path` stays in the folder it is relative to, with nothing in it named as an identity, which
/// has the installation's private key.
fn is_plain(path: &str) -> bool {
    let plain = |part: &str| !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0']);
    path.split('/').all(|part| plain(part) && !is_identity(part))
}

/// Which of `played` (files that `list_played` gave) go back to `save` with the files of the save they were
/// copied with:
/// - the records take the place of those there are, unless those have matches that the account may not have;
/// - what was sent or waits to be, by the folder of its generation, when `save` has none of that name;
/// - the payments that are in no send yet, when `save` has no file of them and every generation goes back;
/// - of the kept copies, the files that `save` does not have.
pub fn played_to_put_back(save: &Path, played: Vec<StoredFile>) -> io::Result<Vec<StoredFile>> {
    let mut taken = Vec::new();
    for generation in played.iter().filter_map(|file| generation_folder(&file.path)) {
        if !taken.contains(&generation) && exists(&within(save, generation))? {
            taken.push(generation);
        }
    }
    let mut stay = Vec::new();
    for file in &played {
        let path = file.path.as_str();
        stay.push(if path == RECORDS {
            has_unsent_matches(&within(save, RECORDS))
        } else if let Some(generation) = generation_folder(path) {
            taken.contains(&generation)
        } else {
            exists(&within(save, path))? || (is_inside(SENDS, path) && !taken.is_empty())
        });
    }
    Ok(played.into_iter().zip(stay).filter(|(_, stays)| !stays).map(|(file, _)| file).collect())
}

/// The folder in SENDS that the file `path` is under: that of one generation of the account's progress.
fn generation_folder(path: &str) -> Option<&str> {
    let name = path.strip_prefix(SENDS)?.strip_prefix('/')?;
    Some(&path[..path.len() - name.len() + name.find('/')?])
}

/// Whether the records in `path` have matches that the account may not have yet, or one that was cut. So it
/// is taken to be with a file that is there and cannot be read.
fn has_unsent_matches(path: &Path) -> bool {
    match fs::read(path) {
        Ok(bytes) => kept_json(&bytes).is_some_and(|records| {
            records["waiting"].as_array().is_some_and(|waiting| !waiting.is_empty()) || !records["match"].is_null()
        }),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    }
}

fn is_inside(folder: &str, path: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// `save` with the relative `path` (with `/`) added.
pub fn within(save: &Path, path: &str) -> PathBuf {
    path.split('/').fold(save.to_path_buf(), |full, part| full.join(part))
}

fn at(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(at(path, error)),
    }
}

/// The entries of `folder` with their names, none when it does not exist.
fn entries(folder: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let read = match fs::read_dir(folder) {
        Ok(read) => read,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(at(folder, error)),
    };
    let mut found = Vec::new();
    for entry in read {
        let path = entry.map_err(|e| at(folder, e))?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()).map(str::to_owned) else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{}: not a name in Unicode", path.display())));
        };
        // A file iCloud keeps only online: it is part of the save and cannot be read here, which is
        // not the same as a save without it.
        if name.starts_with('.') && name.ends_with(".icloud") {
            return Err(io::Error::other(format!("{}: not downloaded from iCloud", path.display())));
        }
        found.push((name, path));
    }
    found.sort();
    Ok(found)
}

/// Adds the files under `folder` (`path` within the save) to `files`. Hidden files are the system's.
fn add_files(folder: &Path, path: &str, depth: usize, files: &mut Vec<String>) -> io::Result<()> {
    if depth > MAX_DEPTH {
        return Err(io::Error::other(format!("{}: folders inside folders without end", folder.display())));
    }
    for (name, full) in entries(folder)? {
        if name.starts_with('.') || is_identity(&name) {
            continue;
        }
        let inner = format!("{path}/{name}");
        if fs::metadata(&full).map_err(|e| at(&full, e))?.is_dir() {
            add_files(&full, &inner, depth + 1, files)?;
        } else {
            files.push(inner);
        }
    }
    Ok(())
}

/// The files of the save in `save`, relative to it. Anything that cannot be read is an error, never
/// a save without that file.
pub fn list(save: &Path) -> io::Result<Vec<String>> {
    let mut files = Vec::new();
    for folder in FOLDERS {
        add_files(&within(save, folder), folder, 0, &mut files)?;
    }
    for folder in FILE_FOLDERS {
        let names = entries(&save.join(folder))?.into_iter().map(|(name, _)| name);
        files.extend(names.filter(|name| is_listed_file(folder, name)).map(|name| format!("{folder}/{name}")));
    }
    files.sort();
    Ok(files)
}

/// The files of OF_WHAT_WAS_PLAYED in `save`, relative to it.
pub fn list_played(save: &Path) -> io::Result<Vec<String>> {
    let mut files = Vec::new();
    for unit in OF_WHAT_WAS_PLAYED {
        let path = within(save, unit);
        if path.is_dir() {
            add_files(&path, unit, 0, &mut files)?;
        } else if exists(&path)? {
            files.push(unit.to_owned());
        }
    }
    files.sort();
    Ok(files)
}

/// A file of a backup, as it was when it was copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredFile {
    /// Relative to the save, with `/` on every system.
    pub path: String,
    pub size: u64,
    /// In lowercase hexadecimal.
    pub sha256: String,
}

/// Writes everything in `source` to `target`; its size and SHA-256.
fn hash_into(source: &mut impl Read, target: &mut impl Write) -> io::Result<(u64, String)> {
    let (mut hasher, mut size, mut buffer) = (Sha256::new(), 0u64, vec![0u8; 64 * 1024]);
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            return Ok((size, hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()));
        }
        hasher.update(&buffer[..read]);
        target.write_all(&buffer[..read])?;
        size += read as u64;
    }
}

/// Copies the file `from` to `to`, on the disk before it returns, and describes what it copied.
fn copy_file(from: &Path, to: &Path, path: &str) -> io::Result<StoredFile> {
    disk::step()?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| at(parent, e))?;
    }
    let mut source = File::open(from).map_err(|e| at(from, e))?;
    let mut target = File::create(to).map_err(|e| at(to, e))?;
    let (size, sha256) = hash_into(&mut source, &mut target).map_err(|e| at(to, e))?;
    target.sync_all().map_err(|e| at(to, e))?;
    Ok(StoredFile { path: path.to_owned(), size, sha256 })
}

/// Copies the `paths` of `save` into `to`, reads each copy back to check it, and describes it.
pub fn copy_out(save: &Path, paths: &[String], to: &Path) -> io::Result<Vec<StoredFile>> {
    let copy = |path: &String| {
        let target = within(to, path);
        let copied = copy_file(&within(save, path), &target, path)?;
        if hash_into(&mut File::open(&target).map_err(|e| at(&target, e))?, &mut io::sink())? != (copied.size, copied.sha256.clone()) {
            return Err(io::Error::other(format!("{}: the copy is not what was read", target.display())));
        }
        Ok(copied)
    };
    paths.iter().map(copy).collect()
}

/// Why new files could not be got ready. The save is as it was.
#[derive(Debug)]
pub enum StageError {
    /// A file to put in is missing, is not the one described, or is none of a save's.
    Damaged(String),
    Io(io::Error),
}

impl From<io::Error> for StageError {
    fn from(error: io::Error) -> Self {
        StageError::Io(error)
    }
}

/// What a swap in progress does, in `swap.json`. It is written once the new files are whole.
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    format: u32,
    /// Whether the swap is being undone, after a failure.
    undo: bool,
    /// Everything that leaves its place: folders, or files of FILE_FOLDERS.
    units: Vec<String>,
    /// Those of them that something new takes the place of.
    incoming: Vec<String>,
}

/// Whether a swap may move `unit`.
fn is_unit(unit: &str) -> bool {
    FOLDERS.contains(&unit)
        || ABOUT_THE_OLD_FILES.contains(&unit)
        || is_played_file(unit)
        || (is_save_file(unit) && FILE_FOLDERS.iter().any(|folder| is_inside(folder, unit)))
}

/// The unit that holds the file `path`.
fn unit_of(path: &str) -> &str {
    FOLDERS.iter().find(|folder| is_inside(folder, path)).copied().unwrap_or(path)
}

/// The units present in `save`, folders with nothing in them included.
fn units(save: &Path) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    for folder in FOLDERS {
        if exists(&within(save, folder))? {
            found.push(folder.to_owned());
        }
    }
    for folder in FILE_FOLDERS {
        let names = entries(&save.join(folder))?.into_iter().map(|(name, _)| name);
        found.extend(names.filter(|name| is_listed_file(folder, name)).map(|name| format!("{folder}/{name}")));
    }
    Ok(found)
}

/// Every top-level name in a saves folder that something of the save in it, or of the other players',
/// is under. A move that replaces the saves takes these.
pub fn top_names(root: &Path) -> io::Result<Vec<String>> {
    let mut names = vec![OWN_FOLDER.to_owned()];
    for unit in units(root)? {
        let name = unit.split('/').next().unwrap_or_default().to_owned();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// Each file of a save, and of what was played in it, with its size and when it was written: another list
/// means that the save changed.
pub type Print = Vec<(String, u64, Option<std::time::SystemTime>)>;

pub fn print_of(save: &Path) -> io::Result<Print> {
    let files = list(save)?.into_iter().chain(list_played(save)?).map(|path| {
        let about = fs::metadata(within(save, &path))?;
        Ok((path, about.len(), about.modified().ok()))
    });
    files.collect()
}

/// What a replacement covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every file of the save.
    Whole,
    /// Every file of the save and what was played in it.
    Reset,
    /// Every file but the finds: the account's progress takes their place, and a find that was not
    /// sent yet is nowhere else.
    Progress,
    /// Only this folder of it, one of FOLDERS.
    Folder(&'static str),
}

/// A file to put in a save.
#[derive(Debug, Clone)]
pub struct Source {
    pub file: PathBuf,
    /// Where it goes, relative to the save.
    pub path: String,
    /// What it has to be; `None` when nothing says it (a backup of a launcher up to 0.8.1).
    pub expected: Option<StoredFile>,
}

/// The files under `folder`, to go to `path` (one of FOLDERS) in a save.
pub fn sources_in(folder: &Path, path: &str) -> io::Result<Vec<Source>> {
    let mut files = Vec::new();
    add_files(folder, path, 0, &mut files)?;
    Ok(files
        .into_iter()
        .map(|file| Source { file: within(folder, &file[path.len() + 1..]), path: file, expected: None })
        .collect())
}

/// New files for a save, copied whole inside it and waiting for `Staged::commit`. Dropped without
/// it, the copy is removed and the save has not changed.
#[derive(Debug)]
pub struct Staged {
    save: PathBuf,
    incoming: Vec<String>,
    /// The files that were copied.
    files: Vec<String>,
    scope: Scope,
    /// Whether `swap.json` is written: from then on it decides what happens to the copy.
    recorded: bool,
}

/// Copies `sources` (none: the save is to be emptied) to take the place of the `scope` of `save`, files of
/// what was played (`played_to_put_back`) each to its own place, checking each against what it has to be. The
/// save itself is not touched yet.
pub fn stage(save: &Path, sources: &[Source], scope: Scope) -> Result<Staged, StageError> {
    recover(save)?;
    let mut staged = Staged { save: save.to_path_buf(), incoming: Vec::new(), files: Vec::new(), scope, recorded: false };
    let new = within(save, SWAP).join("new");
    disk::step()?;
    fs::create_dir_all(&new).map_err(|e| at(&new, e))?;
    for Source { file, path, expected } in sources {
        let unit = unit_of(path);
        if !(is_save_file(path) || is_played_file(path)) || matches!(scope, Scope::Folder(folder) if unit != folder) {
            return Err(StageError::Damaged(format!("{path} is not a file of a save")));
        }
        if !file.is_file() {
            return Err(StageError::Damaged(format!("{path} is missing")));
        }
        let copied = copy_file(file, &within(&new, path), path)?;
        if expected.as_ref().is_some_and(|expected| copied != *expected) {
            return Err(StageError::Damaged(format!("{path} is not the file that was copied")));
        }
        if !staged.incoming.iter().any(|known| known == unit) {
            staged.incoming.push(unit.to_owned());
        }
        staged.files.push(path.clone());
    }
    Ok(staged)
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.recorded {
            discard(&self.save);
        }
    }
}

impl Staged {
    /// Whether the file `path` is one of those to put in the save.
    pub fn brings(&self, path: &str) -> bool {
        self.files.iter().any(|file| file == path)
    }

    /// Puts the new files in the place of the old ones, which are gone when this returns `Ok`. After
    /// an error the old ones are back; when not even that could be done, `swap.json` stays and
    /// `recover` ends it, so `recover` has to run before anything uses the save again.
    pub fn commit(mut self) -> io::Result<()> {
        // Kept until everything is in place, so that no game takes the save in the middle.
        let _lock = lock(&self.save)?;
        // Once `swap.json` is there, a file that does not wait means one already in place.
        let new = within(&self.save, SWAP).join("new");
        if let Some(gone) = self.files.iter().find(|file| !within(&new, file).is_file()) {
            return Err(io::Error::other(format!("{gone} is no longer among the files to put in the save")));
        }
        let mut units: Vec<String> = match self.scope {
            Scope::Whole | Scope::Reset => units(&self.save)?,
            Scope::Progress => units(&self.save)?.into_iter().filter(|unit| !is_inside(FINDS, unit)).collect(),
            Scope::Folder(folder) => vec![folder.to_owned()],
        };
        for unit in &self.incoming {
            if !units.contains(unit) {
                units.push(unit.clone());
            }
        }
        let played = OF_WHAT_WAS_PLAYED.into_iter().filter(|_| self.scope == Scope::Reset);
        for unit in ABOUT_THE_OLD_FILES.into_iter().chain(played) {
            if exists(&within(&self.save, unit))? {
                units.push(unit.to_owned());
            }
        }
        let incoming = std::mem::take(&mut self.incoming);
        let mut journal = Journal { format: JOURNAL_FORMAT, undo: false, units, incoming };
        write_journal(&self.save, &journal)?;
        self.recorded = true;
        if let Err(error) = forward(&self.save, &journal) {
            journal.undo = true;
            // Undone only once that is on record: cut in the middle, it would otherwise be finished
            // the other way.
            write_journal(&self.save, &journal)?;
            back(&self.save, &journal)?;
            finish(&self.save);
            return Err(error);
        }
        finish(&self.save);
        Ok(())
    }
}

/// Writes `swap.json` whole and on the disk, or leaves the one there was.
fn write_journal(save: &Path, journal: &Journal) -> io::Result<()> {
    let text = serde_json::to_vec_pretty(journal).map_err(io::Error::other)?;
    write_whole(&within(save, SWAP).join(JOURNAL), &text)
}

/// Writes `bytes` to `path` through a file beside it, renamed once it is on the disk.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let partial = path.with_file_name(name);
    disk::step()?;
    let mut file = File::create(&partial).map_err(|e| at(&partial, e))?;
    file.write_all(bytes).and_then(|()| file.sync_all()).map_err(|e| at(&partial, e))?;
    drop(file);
    rename(&partial, path)?;
    // The new name itself has to reach the disk too, which on Unix is the folder's to do.
    #[cfg(unix)]
    if let Some(folder) = path.parent().and_then(|folder| File::open(folder).ok()) {
        let _ = folder.sync_all();
    }
    Ok(())
}

/// What one of the files that the runtime keeps in `azura-save` holds: the SHA-256 of the rest is on its
/// first line, and the rest is JSON. `None` when it is not whole.
pub fn kept_json(bytes: &[u8]) -> Option<serde_json::Value> {
    let line = bytes.iter().position(|byte| *byte == b'\n')?;
    let (sum, text) = (&bytes[..line], &bytes[line + 1..]);
    if sum != sha256(text).as_bytes() {
        return None;
    }
    serde_json::from_slice(text).ok()
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Writes `json` in `path` as the runtime does.
#[cfg(test)]
pub fn write_kept(path: &Path, json: &serde_json::Value) {
    let text = json.to_string();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("{}\n{text}", sha256(text.as_bytes()))).unwrap();
}

/// Renames `from` to `to`, whose folder is made when it is missing.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    disk::step()?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| at(parent, e))?;
    }
    fs::rename(from, to).map_err(|e| at(from, e))
}

/// Moves `from` out of the way: to `to`, or, when something is already there, to a folder of
/// `azura-save/damaged`. That happens only when a game ran between a cut and its recovery: what it
/// wrote belongs to neither save.
fn retire(save: &Path, from: &Path, to: &Path, unit: &str) -> io::Result<()> {
    if !exists(to)? {
        return rename(from, to);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    rename(from, &within(&save.join(OWN_FOLDER).join("damaged").join(format!("swap-{now}")), unit))
}

/// Puts each new unit in place, the old one going to `swap/old`. Run again after a cut, it goes on
/// from where it was: a unit still in `swap/new` has not been put in place yet.
fn forward(save: &Path, journal: &Journal) -> io::Result<()> {
    let swap = within(save, SWAP);
    for unit in &journal.units {
        let (current, new, old) = (within(save, unit), within(&swap.join("new"), unit), within(&swap.join("old"), unit));
        let waiting = exists(&new)?;
        if journal.incoming.contains(unit) && !waiting {
            continue;
        }
        if exists(&current)? {
            retire(save, &current, &old, unit)?;
        }
        if waiting {
            rename(&new, &current)?;
        }
    }
    Ok(())
}

/// Undoes `forward`, wherever it stopped.
fn back(save: &Path, journal: &Journal) -> io::Result<()> {
    let swap = within(save, SWAP);
    for unit in journal.units.iter().rev() {
        let (current, new, old) = (within(save, unit), within(&swap.join("new"), unit), within(&swap.join("old"), unit));
        // The new one is in place when it was expected and no longer waits.
        if journal.incoming.contains(unit) && !exists(&new)? && exists(&current)? {
            rename(&current, &new)?;
        }
        if exists(&old)? {
            if exists(&current)? {
                retire(save, &current, &new, unit)?;
            }
            rename(&old, &current)?;
        }
    }
    Ok(())
}

/// Ends a swap that is done or undone: `swap.json` goes first, so what a failure here leaves behind
/// means nothing and is removed later.
fn finish(save: &Path) {
    let swap = within(save, SWAP);
    if disk::step().and_then(|()| fs::remove_file(swap.join(JOURNAL))).is_err() {
        // Everything is in place, and going through it again changes nothing.
        log::warn!("The record of a finished replacement stays in {}", swap.display());
        return;
    }
    discard(save);
}

/// Removes the swap's folder, and `azura-save` with it when nothing else is there.
fn discard(save: &Path) {
    if disk::step().and_then(|()| fs::remove_dir_all(within(save, SWAP))).is_ok() {
        let _ = fs::remove_dir(save.join(OWN_FOLDER));
    }
}

/// Finishes (or undoes) a replacement of `save` that was cut, and says whether there was one. Needed
/// before anything reads the save or a game starts on it. An error leaves it for the next time: until
/// then the save may be half of each, so nothing must use it.
pub fn recover(save: &Path) -> io::Result<bool> {
    let swap = within(save, SWAP);
    let path = swap.join(JOURNAL);
    let text = match fs::read(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // Without its record, a swap never got to touch the save.
            if exists(&swap)? {
                discard(save);
            }
            return Ok(false);
        }
        Err(error) => return Err(at(&path, error)),
    };
    let _lock = lock(save)?;
    let journal: Journal = serde_json::from_slice(&text).map_err(|e| at(&path, e.into()))?;
    if journal.format != JOURNAL_FORMAT || !journal.units.iter().chain(&journal.incoming).all(|unit| is_unit(unit)) {
        return Err(io::Error::other(format!("{}: not a replacement this launcher knows", path.display())));
    }
    if journal.undo {
        back(save, &journal)?;
    } else {
        forward(save, &journal)?;
    }
    log::info!("A replacement of the save that was cut is now {}.", if journal.undo { "undone" } else { "finished" });
    finish(save);
    Ok(true)
}

/// Why a save cannot change now: a game runs on it.
#[derive(Debug)]
struct InUse(PathBuf);

impl std::fmt::Display for InUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: a game is running on this save", self.0.display())
    }
}

impl std::error::Error for InUse {}

/// Whether `error` says that a game runs on the save.
pub fn is_in_use(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<InUse>())
}

/// Takes the lock that a game holds while it runs on `save`, until what this returns is dropped; an
/// error (`is_in_use`) when a game has it, which is known after LOCK_WAIT. `None` when no game
/// has ever run on the save with a lock, or the disk has none, as some network folders: the runtime goes on
/// without it there too.
pub fn lock(save: &Path) -> io::Result<Option<File>> {
    lock_within(save, LOCK_WAIT)
}

/// `lock`, trying for as long as `wait` while it is taken.
fn lock_within(save: &Path, wait: Duration) -> io::Result<Option<File>> {
    let path = within(save, LOCK_FILE);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(at(&path, error)),
    };
    let until = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(15)),
            Err(fs::TryLockError::WouldBlock) => return Err(io::Error::other(InUse(save.to_path_buf()))),
            Err(fs::TryLockError::Error(error)) => {
                log::warn!("{} cannot be locked: {error}", path.display());
                return Ok(None);
            }
        }
    }
}

/// Lets the tests make a step on the disk fail.
pub mod disk {
    /// Called before each change to the disk; in the launcher it always goes on.
    #[cfg(not(test))]
    pub fn step() -> std::io::Result<()> {
        Ok(())
    }

    #[cfg(test)]
    pub use faults::step;

    #[cfg(test)]
    pub mod faults {
        use std::cell::Cell;

        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Fault {
            /// The step fails and the following ones work: a file in use, a disk full for a moment.
            Once,
            /// The step and every later one fail: nothing more reaches the disk, as when the
            /// launcher is killed there.
            Cut,
            /// The step fails, and after this many more the rest does as in Cut: the launcher is
            /// killed while it undoes what it was doing.
            OnceThenCut(usize),
        }

        thread_local! {
            static NEXT: Cell<Option<(usize, Fault)>> = const { Cell::new(None) };
            static HIT: Cell<bool> = const { Cell::new(false) };
        }

        pub fn step() -> std::io::Result<()> {
            match NEXT.get() {
                None => Ok(()),
                Some((0, fault)) => {
                    HIT.set(true);
                    match fault {
                        Fault::Once => NEXT.set(None),
                        Fault::Cut => {}
                        Fault::OnceThenCut(more) => NEXT.set(Some((more, Fault::Cut))),
                    }
                    Err(std::io::Error::other("a fault of the test"))
                }
                Some((left, fault)) => {
                    NEXT.set(Some((left - 1, fault)));
                    Ok(())
                }
            }
        }

        /// Runs `work` with its step number `at` failing. Returns its result and whether it got that
        /// far: a test goes through every step by adding one until it does not.
        pub fn with<T>(at: usize, fault: Fault, work: impl FnOnce() -> T) -> (T, bool) {
            HIT.set(false);
            NEXT.set(Some((at, fault)));
            let result = work();
            NEXT.set(None);
            (result, HIT.get())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempFolder, example_files, example_save, files_in};

    #[test]
    fn only_the_players_files_are_a_saves() {
        for path in [
            "4D5308AB/player/1/63E83FFF",
            "4D5308AB/profile/Anya Test (1)/63E83FFE",
            "B13EBABEBABEBABE/4D5308AB/Headers/00000001/GearsCheckpoint.header",
            "achievements/4D5308AB.toml",
            "achievements/4D5308AB-packs.txt",
            "finds/4D5308AB.toml",
        ] {
            assert!(is_save_file(path), "{path}");
        }
        for path in [
            "",
            "identity.toml",
            "identity.toml.bad",
            "4D5308AB/profile/identity.toml",
            "4D5308AB/player/1/IDENTITY.TOML.tmp",
            "4D5308AB/player",
            "4D5308AB/playerx/1",
            "4D5308AB/player/../../identity.toml",
            "4D5308AB/player//1",
            "4D5308AB/player/./1",
            "4D5308AB/player/1\\..\\..\\x",
            "4D5308AB/player/C:x",
            "/4D5308AB/player/1",
            "0000000000000000/4D5308AB/00000002/x",
            "achievements/OTHER.toml",
            "achievements/4D5308AB-x/y.txt",
            "finds/4D5308AB-x.txt",
            "players/2/achievements/4D5308AB.toml",
            "azura-save/checks.toml",
            "azura-save/save.toml",
            "cache/x",
        ] {
            assert!(!is_save_file(path), "{path}");
        }
    }

    #[test]
    fn only_what_was_played_goes_back_to_where_it_was() {
        for path in ["azura-save/records.json", "azura-save/sends/payments.json", "azura-save/sends/1000/1.json", "azura-save/kept-progress/whole/1/azura-save/records.json"] {
            assert!(is_played_file(path) && is_unit(path) && !is_save_file(path), "{path}");
        }
        for path in [
            "",
            "azura-save/save.toml",
            "azura-save/records.json/x/../../save.toml",
            "azura-save/recordsx.json",
            "azura-save/sends/../save.toml",
            "azura-save/sends/..\\..\\x",
            "azura-save/sends/C:x",
            "azura-save/sends//1",
            "azura-save/sends/",
            "/azura-save/sends/1",
            "azura-save/sends/1000/identity.toml",
            "azura-save/kept-progress/IDENTITY.toml.tmp",
            "identity.toml",
            "sends/1",
        ] {
            assert!(!is_played_file(path) && !is_unit(path), "{path}");
        }
        assert_eq!(generation_folder("azura-save/sends/1000/1.json"), Some("azura-save/sends/1000"));
        for path in ["azura-save/sends/payments.json", "azura-save/sendsx/1/2", RECORDS] {
            assert_eq!(generation_folder(path), None, "{path}");
        }
    }

    #[test]
    fn a_save_that_is_not_there_has_no_files_and_one_that_cannot_be_read_is_an_error() {
        let root = TempFolder::new("list-save");
        assert_eq!(list(&root.join("none")).unwrap(), Vec::<String>::new());
        // A file where a folder of the save should be.
        fs::create_dir_all(root.join("4D5308AB")).unwrap();
        fs::write(root.join("4D5308AB/player"), "not a folder").unwrap();
        assert!(list(&root).is_err());
    }

    #[test]
    fn a_game_that_ran_before_the_recovery_loses_nothing_and_mixes_nothing() {
        let root = TempFolder::new("swap-game-ran");
        example_save(&root, "old", true);
        let staged = stage(&root, &[], Scope::Whole).unwrap();
        // Cut once the first folder has left its place.
        let (result, reached) = disk::faults::with(3, disk::faults::Fault::Cut, || staged.commit());
        assert!(result.is_err() && reached);
        assert!(!root.join("4D5308AB/player").exists() && root.join(PROFILES).exists());
        // A game started from outside the launcher writes a new profile.
        fs::create_dir_all(root.join("4D5308AB/player/1")).unwrap();
        fs::write(root.join("4D5308AB/player/1/63E83FFF"), "of the game").unwrap();
        assert!(recover(&root).unwrap());
        assert_eq!(list(&root).unwrap(), Vec::<String>::new());
        let aside = files_in(&root.join("azura-save/damaged"));
        assert!(aside.iter().any(|(_, text)| text == "of the game"), "{aside:?}");
        assert!(!recover(&root).unwrap(), "there is nothing left to end");
    }

    #[test]
    fn an_undo_that_is_cut_ends_as_an_undo() {
        let mut undone = 0;
        for step in 0..12 {
            for more in 0..14 {
                let root = TempFolder::new("undo-cut");
                example_save(&root, "old", true);
                let staged = stage(&root, &sources_in(&root.join(PROFILES), PROFILES).unwrap(), Scope::Whole).unwrap();
                let (result, reached) = disk::faults::with(step, disk::faults::Fault::OnceThenCut(more), || staged.commit());
                let record = fs::read_to_string(root.join(SWAP).join(JOURNAL)).unwrap_or_default();
                recover(&root).unwrap();
                if reached && record.contains("\"undo\": true") {
                    undone += 1;
                    let kept: Vec<_> = files_in(&root).into_iter().filter(|(path, _)| is_save_file(path)).collect();
                    let old = example_files("old", true);
                    assert!(old.iter().all(|file| kept.contains(file)), "step {step}, {more} more: {result:?} {kept:?}");
                }
            }
        }
        assert!(undone > 20, "only {undone}");
    }

    #[test]
    fn a_record_this_launcher_does_not_know_stops_everything() {
        for text in [
            "{",
            r#"{"format":2,"undo":false,"units":[],"incoming":[]}"#,
            r#"{"format":1,"undo":false,"units":["identity.toml"],"incoming":[]}"#,
            r#"{"format":1,"undo":false,"units":["../elsewhere"],"incoming":[]}"#,
        ] {
            let root = TempFolder::new("swap-unknown");
            example_save(&root, "old", true);
            fs::create_dir_all(root.join(SWAP)).unwrap();
            fs::write(root.join(SWAP).join(JOURNAL), text).unwrap();
            let before = files_in(&root);
            assert!(recover(&root).is_err(), "{text}");
            assert!(stage(&root, &[], Scope::Whole).is_err(), "{text}");
            assert_eq!(files_in(&root), before, "{text}");
        }
    }

    #[test]
    fn new_files_left_waiting_with_no_record_are_removed() {
        let root = TempFolder::new("swap-waiting");
        example_save(&root, "old", false);
        let before = files_in(&root);
        std::mem::forget(stage(&root, &sources_in(&root.join(PROFILES), PROFILES).unwrap(), Scope::Whole).unwrap());
        assert!(root.join(SWAP).join("new").is_dir());
        assert!(!recover(&root).unwrap());
        assert_eq!(files_in(&root), before);
        // Dropped without being put in place, they go too.
        drop(stage(&root, &[], Scope::Whole).unwrap());
        assert_eq!(files_in(&root), before);
        assert!(example_files("old", false).iter().all(|file| before.contains(file)));
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_that_a_started_program_has_a_copy_of_is_waited_for() {
        use std::process::{Command, Stdio};

        let save = TempFolder::new("lock-copy");
        fs::create_dir_all(within(&save, OWN_FOLDER)).unwrap();
        fs::write(within(&save, LOCK_FILE), "").unwrap();
        let ours = lock(&save).unwrap().unwrap();
        // It has the only copy of the locked file, as its output, until its input ends.
        let mut program = Command::new("/bin/sh").args(["-c", "read end"]).stdin(Stdio::piped()).stdout(ours).spawn().unwrap();
        let asked = Instant::now();
        assert!(is_in_use(&lock(&save).unwrap_err()));
        assert!(asked.elapsed() >= LOCK_WAIT);
        let input = program.stdin.take();
        let ends = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(input);
        });
        // Much longer than it takes, for a machine that is busy.
        assert!(lock_within(&save, Duration::from_secs(30)).unwrap().is_some());
        ends.join().unwrap();
        program.wait().unwrap();
    }

    #[test]
    fn files_taken_away_before_the_swap_stop_it() {
        let (save, backup) = (TempFolder::new("taken-save"), TempFolder::new("taken-backup"));
        example_save(&save, "old", true);
        example_save(&backup, "new", true);
        let paths = list(&backup).unwrap();
        let before = files_in(&save);
        let sources: Vec<Source> = paths.iter().map(|path| Source { file: within(&backup, path), path: path.clone(), expected: None }).collect();
        // Everything that waited, a folder of it, or one file.
        for taken in ["", "new/4D5308AB", &format!("new/{}", paths[0])] {
            let staged = stage(&save, &sources, Scope::Whole).unwrap();
            let path = within(&save, SWAP).join(taken);
            if path.is_dir() { fs::remove_dir_all(path).unwrap() } else { fs::remove_file(path).unwrap() }
            assert!(staged.commit().is_err());
            assert_eq!(files_in(&save), before, "{taken}");
        }
    }
}
