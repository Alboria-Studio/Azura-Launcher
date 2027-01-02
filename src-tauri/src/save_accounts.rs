//! Whose each save is: one save per Alboria account, and one for playing without an account.
//!
//! The first save is the saves folder itself, and each other one is `players/<n>` in it, with the
//! same inside (`save_files.rs`). A save says in `azura-save/save.toml` which account it belongs to:
//!
//! ```toml
//! format = 1
//! account = 42                 # left out while nobody owns the save
//! ownership = "provisional"    # "confirmed" once its progress is in the account
//! made_at = 1700000000000
//! generation = 1               # of the account's progress that the save goes with
//! started_at = 1700000000000   # when that generation started, as the service gave it (ms)
//! seen_generation = 1          # the newest the launcher has seen of the account's progress
//! seen_started_at = 1700000000000
//! seen_revision = 57
//! undone_told = ["a1…/3"]      # sends taken off that the player was told of
//! left_out_told = ["a1…/7"]    # sends with values left out that the player was told of
//! given_up = ["b2…"]          # streams of the starts with no answer, or given up
//! other_save_told = true       # the player knows of the save here that nobody owns; left out until then
//! ```
//!
//! A generation is known by its `started_at`: once the service was put back from a copy of its own, two
//! different ones can have the same number, and a later one a lower number.
//!
//! A `save.toml` that cannot be read leaves the owner unknown, which is not the same as nobody: that
//! save is given to nobody. So does its absence in `players/<n>`, whose saves always have one. There
//! is no list of the saves, so one damaged file loses no other. The save of a deleted account has
//! `account = 0` and `ownership = "left"`: 0 is no account, so the runtime opens it for nobody.
//!
//! Two more files go with an account's save while its progress starts from it: `start.json`, what is
//! sent and has no answer yet (`Start`), and `started.json`, the values it sent, which the runtime
//! takes for those that the save and the account share. And `answered.json` is what the service said of
//! that progress right before the game started (`put_answer`), so that the game goes on from what other
//! computers sent, and a new one does not start from nothing.
//!
//! The runtime opens the save (`--save_account=<id>` or `none`): the one of that account, or a new
//! one when it has none. It cannot know whether an account has progress on the server, so it never
//! gives a save without owner to an account. The launcher does, here, with the game closed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, value};

use crate::save_files;

/// The folder of the saves beside the first one.
pub const PLAYERS: &str = "players";
const OWNER_FILE: &str = "azura-save/save.toml";
const OWNER_FORMAT: i64 = 1;
const START_FILE: &str = "azura-save/start.json";
/// The values that the start sent. A restore, a reset and the account's progress taking the save's
/// place remove it (`save_files.rs`).
pub const BASE_FILE: &str = "azura-save/started.json";
const START_FORMAT: u32 = 1;
/// What the service answered about the account's progress as the game was started. The runtime only reads
/// it, and takes it when it is later than what it knows.
pub const ANSWER_FILE: &str = "azura-save/answered.json";
const ANSWER_FORMAT: u32 = 1;
/// The format of the runtime's files of what is sent.
const SENDS_FORMAT: u32 = 1;
/// The number of the first folder in PLAYERS: the save in the saves folder itself is the first.
const FIRST_NUMBER: u32 = 2;

/// Whose a save is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Nobody,
    /// `confirmed` once the account's progress started from this save, or joined it.
    Account { id: u64, confirmed: bool },
    /// Nobody's since its account was deleted: it is kept, and played by nobody.
    Left,
    /// Nothing says it to this launcher.
    Unknown,
}

/// Who plays: an account, or nobody signed in.
pub type Player = Option<u64>;

/// What the service last said about an account's progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    NotStarted,
    /// `empty_start`: it started with no save and none was chosen yet, so one still can be.
    Started { empty_start: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    pub folder: PathBuf,
    pub owner: Owner,
}

/// The owner `save.toml` names in the save `folder`; nobody without that file.
fn owner_of(folder: &Path) -> Owner {
    let text = match fs::read_to_string(save_files::within(folder, OWNER_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Owner::Nobody,
        Err(_) => return Owner::Unknown,
    };
    owner_in(&text).unwrap_or(Owner::Unknown)
}

/// The owner in the text of a `save.toml`; `None` when it does not say one clearly.
fn owner_in(text: &str) -> Option<Owner> {
    // Every writing of it ends a line: without that, the file is cut.
    if !text.ends_with('\n') {
        return None;
    }
    let document: DocumentMut = text.parse().ok()?;
    if document.get("format")?.as_integer()? != OWNER_FORMAT {
        return None;
    }
    let Some(account) = document.get("account") else {
        return Some(Owner::Nobody);
    };
    let id = u64::try_from(account.as_integer()?).ok()?;
    match document.get("ownership")?.as_str()? {
        "left" if id == 0 => Some(Owner::Left),
        _ if id == 0 => None,
        "provisional" => Some(Owner::Account { id, confirmed: false }),
        "confirmed" => Some(Owner::Account { id, confirmed: true }),
        _ => None,
    }
}

/// The folders in PLAYERS with a number for a name, in order. A folder that cannot be read is an
/// error: an account's save in it must not pass for one that is not there.
fn numbered(root: &Path) -> io::Result<Vec<(u32, PathBuf)>> {
    let read = match fs::read_dir(root.join(PLAYERS)) {
        Ok(read) => read,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in read {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Only the number as it is written here: "02" and "+2" are not the folder "2".
        let number = name.parse::<u32>().ok().filter(|number| *number >= FIRST_NUMBER && number.to_string() == name);
        if let Some(number) = number.filter(|_| entry.path().is_dir()) {
            found.push((number, entry.path()));
        }
    }
    found.sort();
    Ok(found)
}

/// Every save in the saves folder `root`, the one in the folder itself first.
pub fn saves_in(root: &Path) -> io::Result<Vec<Save>> {
    let first = Save { owner: owner_of(root), folder: root.to_path_buf() };
    let others = numbered(root)?.into_iter().map(|(_, folder)| {
        let named = save_files::within(&folder, OWNER_FILE).exists();
        Save { owner: if named { owner_of(&folder) } else { Owner::Unknown }, folder }
    });
    Ok(std::iter::once(first).chain(others).collect())
}

/// The save the runtime opens for `player`, `None` when it would make a new one. Of several, the one
/// whose progress is in the account, and else the first in the order of `saves_in`.
fn save_of(saves: &[Save], player: Player) -> Option<&Save> {
    let theirs = |save: &&Save| match (save.owner, player) {
        (Owner::Nobody, None) => true,
        (Owner::Account { id, .. }, Some(account)) => id == account,
        _ => false,
    };
    let confirmed = |save: &&Save| matches!(save.owner, Owner::Account { confirmed: true, .. });
    saves.iter().filter(theirs).find(confirmed).or_else(|| saves.iter().find(theirs))
}

/// Whether the save has files, or cannot be looked at: there may be something of somebody's in it.
pub fn holds_files(save: &Save) -> bool {
    save_files::list(&save.folder).map_or(true, |files| !files.is_empty())
}

/// The folder a new save goes to.
fn new_folder(root: &Path) -> io::Result<PathBuf> {
    let next = numbered(root)?.last().map_or(FIRST_NUMBER, |(number, _)| number + 1);
    Ok(root.join(PLAYERS).join(next.to_string()))
}

/// Which save is played now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    /// Its folder, which does not exist yet for a new save.
    pub folder: PathBuf,
    /// Whose save the runtime is asked for: the account's, or the one nobody owns.
    pub player: Player,
    pub owner: Owner,
}

impl Active {
    /// Whether it is `account`'s save and goes with that account's progress.
    pub fn goes_with(&self, account: u64) -> bool {
        self.player == Some(account) && self.owner == Owner::Account { id: account, confirmed: true }
    }

    /// The runtime's option that opens this save.
    pub fn argument(&self) -> String {
        match self.player {
            Some(id) => format!("--save_account={id}"),
            None => "--save_account=none".to_owned(),
        }
    }
}

/// The save `player` plays, with what the service last said of their progress (`None`: no answer
/// yet). It changes nothing.
///
/// An account with a save of its own here always plays that one. Without one, it plays the save
/// nobody owns, which stays nobody's, until it is known whether that save can be its own, and while
/// the player can still choose it (`empty_start`). Once the account is known to have other progress,
/// that save is left alone and the account gets a new one. With no answer nothing is made for the
/// account: a new save, when there is none without owner, has none either.
pub fn active(root: &Path, player: Player, standing: Option<Standing>) -> io::Result<Active> {
    let saves = saves_in(root)?;
    let found = |save: &Save, player| Active { folder: save.folder.clone(), player, owner: save.owner };
    if let Some(save) = save_of(&saves, player) {
        return Ok(found(save, player));
    }
    let settled = standing == Some(Standing::Started { empty_start: false });
    if let Some(save) = save_of(&saves, None).filter(|_| !settled) {
        return Ok(found(save, None));
    }
    Ok(Active { folder: new_folder(root)?, player: player.filter(|_| standing.is_some()), owner: Owner::Nobody })
}

/// Gives the save nobody owns to `account` when it has none here and may have that one: the service
/// said that its progress has not started, or the save has nothing in it to leave for anybody else.
/// The mark is provisional until the progress is in the account. Returns whether it did. Only with
/// the game closed.
pub fn settle(root: &Path, account: u64, standing: Standing) -> io::Result<bool> {
    let saves = saves_in(root)?;
    if save_of(&saves, Some(account)).is_some() {
        return Ok(false);
    }
    let Some(free) = save_of(&saves, None) else {
        return Ok(false);
    };
    if standing != Standing::NotStarted && !save_files::list(&free.folder)?.is_empty() {
        return Ok(false);
    }
    mark(&free.folder, account, false)?;
    Ok(true)
}

/// The save here that nobody owns, when it has files: the one that the runtime opens with no account. It is
/// played beside an account's own, which stays as it is.
pub fn nobodys(root: &Path) -> io::Result<Option<Active>> {
    let saves = saves_in(root)?;
    let save = save_of(&saves, None).filter(|save| holds_files(save));
    Ok(save.map(|save| Active { folder: save.folder.clone(), player: None, owner: save.owner }))
}

/// Notes in the save `folder` of `account` that the player was told of the one here that nobody owns.
pub fn tell_other(folder: &Path, account: u64) -> io::Result<()> {
    write_record(folder, account, &Record { other_told: true, ..record_of(folder) })
}

/// The same for the save that `account` has in `root`, when it has one.
pub fn tell_other_of(root: &Path, account: u64) -> io::Result<()> {
    match save_of(&saves_in(root)?, Some(account)) {
        Some(save) => tell_other(&save.folder, account),
        None => Ok(()),
    }
}

/// Settles which save `account` plays with a runtime that has one for each account and keeps no progress
/// in it: the one nobody owns, or a new one. Nothing is asked of the service. Only with the game closed.
pub fn settle_here(root: &Path, account: u64) -> io::Result<()> {
    settle(root, account, Standing::NotStarted)?;
    ensure(&active(root, Some(account), Some(Standing::NotStarted))?)
}

/// Makes sure that `active` exists and says whose it is, before the launcher writes files in it: the
/// runtime would not find a new save that does not say it, nobody's included.
pub fn ensure(active: &Active) -> io::Result<()> {
    let one_of_players = active.folder.parent().and_then(Path::file_name).is_some_and(|name| name == PLAYERS);
    match (active.player, active.owner) {
        (Some(id), Owner::Nobody) => mark(&active.folder, id, false),
        (None, Owner::Nobody) if one_of_players && !save_files::within(&active.folder, OWNER_FILE).exists() => edit(&active.folder, |_| {}),
        _ => fs::create_dir_all(&active.folder),
    }
}

/// A start of the account's progress from a save: what is sent, whole, until the service answers.
///
/// It goes again as it was written, whatever is played meanwhile: the service then knows it for the
/// same one, and what was earned since is above what it holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    format: u32,
    account: u64,
    /// The body of the start; nothing once it was answered.
    pub body: Option<Value>,
    /// The generation the service gave it.
    pub generation: Option<u64>,
    /// When that generation started, as the service gave it.
    pub started_at: Option<u64>,
    /// The moment of the account's progress whose place it takes, when it does.
    pub replaces: Option<Moment>,
    /// The files of the first whole copy, by name in base64, read together with the values and sent
    /// after the start.
    pub copy: Option<Value>,
    /// The development build with which the service refused what is left to send. It does not go again by
    /// itself from that one.
    pub refused: Option<String>,
}

impl Start {
    pub fn new(account: u64, body: Value, replaces: Option<Moment>, copy: Option<Value>) -> Self {
        Self { format: START_FORMAT, account, body: Some(body), generation: None, started_at: None, replaces, copy, refused: None }
    }

    /// The same once the service gave it the generation of `now`: what is left to send is the copy.
    pub fn answered(self, now: Moment) -> Self {
        Self { body: None, generation: Some(now.generation), started_at: Some(now.started_at), ..self }
    }

    /// The same once the service refused it for being of the development build `game`.
    pub fn refused_for(self, game: String) -> Self {
        Self { refused: Some(game), ..self }
    }

    /// Whether it starts the account's progress from nothing.
    pub fn is_empty(&self) -> bool {
        self.body.as_ref().is_some_and(|body| body["empty"] == true)
    }
}

/// The start sent from the save `folder` of `account` that is not over. One that cannot be read is an
/// error: the service may have it.
pub fn start_of(folder: &Path, account: u64) -> io::Result<Option<Start>> {
    let text = match fs::read(save_files::within(folder, START_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let start: Start = serde_json::from_slice(&text).map_err(|error| io::Error::other(format!("{START_FILE}: {error}")))?;
    if start.format != START_FORMAT {
        return Err(io::Error::other(format!("{START_FILE}: format {}", start.format)));
    }
    Ok(Some(start).filter(|start| start.account == account))
}

fn check_owner(folder: &Path, account: u64) -> io::Result<()> {
    match owner_of(folder) {
        Owner::Account { id, .. } if id == account => Ok(()),
        _ => Err(io::Error::other(format!("{}: the save is not this account's", folder.display()))),
    }
}

/// Writes `start` in the save `folder` before it is sent. The values go first in a file of their own,
/// for the runtime, which counts them only once `save.toml` has the generation.
pub fn write_start(folder: &Path, start: &Start) -> io::Result<()> {
    check_owner(folder, start.account)?;
    if let Some(body) = &start.body {
        // Known before any file has it: cut after the next one, the runtime may mark the records with it.
        let mut given_up = unanswered_streams(folder, start.account)?;
        given_up.extend(body["stream"].as_str().filter(|stream| !given_up.iter().any(|known| known == stream)).map(str::to_owned));
        write_record(folder, start.account, &Record { given_up, ..record_of(folder) })?;
        let part = |key: &str| body.get(key).cloned().unwrap_or(json!({}));
        let base = json!({
            "format": START_FORMAT, "account": start.account, "stream": body["stream"], "table": body["table"],
            "values": part("values"), "achievements": part("achievements"),
            // Said also when the start has none.
            "records": body.get("records").cloned().unwrap_or(json!([])),
        });
        save_files::write_whole(&save_files::within(folder, BASE_FILE), base.to_string().as_bytes())?;
    }
    let text = serde_json::to_vec(start).map_err(io::Error::other)?;
    save_files::write_whole(&save_files::within(folder, START_FILE), &text)
}

fn remove(folder: &Path, file: &str) -> io::Result<()> {
    match fs::remove_file(save_files::within(folder, file)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Forgets the start of the save `folder`, which is over.
pub fn end_start(folder: &Path) -> io::Result<()> {
    remove(folder, START_FILE)
}

/// The streams of the starts from the save `folder` of `account` that have no answer, the one that is still
/// kept included.
pub fn unanswered_streams(folder: &Path, account: u64) -> io::Result<Vec<String>> {
    let mut streams = record_of(folder).given_up;
    let kept = start_of(folder, account)?.and_then(|start| Some(start.body?["stream"].as_str()?.to_owned()));
    if let Some(stream) = kept.filter(|stream| !streams.contains(stream)) {
        streams.push(stream);
    }
    Ok(streams)
}

/// Gives up the start of the save `folder` of `account`, which the service does not have, with its values.
pub fn drop_start(folder: &Path, account: u64) -> io::Result<()> {
    let given_up = unanswered_streams(folder, account)?;
    write_record(folder, account, &Record { given_up, ..record_of(folder) })?;
    remove_start(folder)
}

fn remove_start(folder: &Path) -> io::Result<()> {
    remove(folder, START_FILE)?;
    remove(folder, BASE_FILE)
}

/// What the service said when it was asked how an account's progress is.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// Its whole answer.
    Answer(Value),
    /// It has no such thing (404).
    NotFound,
}

/// What the service said of the progress of `account`, asked with the name of the `stream` that the save's
/// sends go in, when the save has one.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub account: u64,
    pub stream: Option<String>,
    pub said: Said,
}

/// The name of the stream that the sends of the save `folder` go in, for the progress that it goes with. The
/// runtime keeps it in `azura-save/sends/<started_at>/state.json`, which is only read. `None` when there is
/// none, or the file is not whole.
pub fn stream_of(folder: &Path) -> Option<String> {
    let started_at = record_of(folder).started_at?;
    let bytes = fs::read(save_files::within(folder, &format!("azura-save/sends/{started_at}/state.json"))).ok()?;
    let state = save_files::kept_json(&bytes).filter(|state| state["format"] == SENDS_FORMAT)?;
    state["stream"].as_str().filter(|stream| !stream.is_empty()).map(str::to_owned)
}

/// Removes the service's answer from the save `folder`, and what a write of it that was cut left.
fn remove_answer(folder: &Path) -> io::Result<()> {
    remove(folder, ANSWER_FILE)?;
    remove(folder, &format!("{ANSWER_FILE}.tmp"))
}

/// Leaves in the save `active`, which the game is about to open, `answer` for the runtime, or no answer at
/// all: with none, or with one of an account whose progress this save does not go with, the file of an
/// earlier start goes. Returns whether the answer is there. Nothing changes when a game runs on the save.
pub fn put_answer(active: &Active, answer: Option<&Answer>) -> io::Result<bool> {
    let _lock = save_files::lock(&active.folder)?;
    // First of all, so that no older one stays when the new one cannot be written.
    remove_answer(&active.folder)?;
    let Some(Answer { account, stream, said }) = answer.filter(|answer| active.goes_with(answer.account)) else {
        return Ok(false);
    };
    let mut file = json!({ "format": ANSWER_FORMAT, "account": account });
    match said {
        Said::Answer(answer) => {
            file["answer"] = answer.clone();
            if let Some(stream) = stream {
                file["stream"] = json!(stream);
            }
        }
        Said::NotFound => file["status"] = json!(404),
    }
    save_files::write_whole(&save_files::within(&active.folder, ANSWER_FILE), file.to_string().as_bytes())?;
    Ok(true)
}

/// Whether the save still holds the files that its start was read from, played on or not: a restore or
/// a reset takes the values away.
pub fn has_base(folder: &Path) -> bool {
    save_files::within(folder, BASE_FILE).exists()
}

/// A moment of the account's progress: its generation and, in it, its revision. The later one is the
/// greater: by when the generation started, which is what tells it from any other, and then by revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Moment {
    /// When the generation started, by the service's clock (ms).
    pub started_at: u64,
    pub revision: u64,
    /// The generation's number, which the service wants beside `started_at`. Last, as it orders nothing.
    pub generation: u64,
}

/// What `save.toml` says of the account's progress that the save goes with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    pub generation: Option<u64>,
    /// When that generation started, as the service gave it.
    pub started_at: Option<u64>,
    /// The newest state the launcher has seen.
    pub seen: Option<Moment>,
    /// The sends taken off that the player was told of, as `<stream>/<sequence>`.
    pub undone_told: Vec<String>,
    /// The sends that count without some of their values that the player was told of, written the same. Apart
    /// from those taken off: each list is cleared by what its own entries in the service's answer say.
    pub left_out_told: Vec<String>,
    /// The streams of the starts made from this save, the one that waits for its answer and those given up,
    /// until the save goes with a progress: the runtime may have marked the records of Horde and Beast with
    /// one of them, and they are this save's.
    pub given_up: Vec<String>,
    /// The player was told, playing with this save, of the one here that nobody owns.
    pub other_told: bool,
}

/// The record of the save `folder`, empty when there is none.
pub fn record_of(folder: &Path) -> Record {
    let text = fs::read_to_string(save_files::within(folder, OWNER_FILE)).unwrap_or_default();
    let Ok(document) = text.parse::<DocumentMut>() else {
        return Record::default();
    };
    let number = |key: &str| u64::try_from(document.get(key)?.as_integer()?).ok();
    let seen = || {
        Some(Moment { started_at: number("seen_started_at")?, revision: number("seen_revision")?, generation: number("seen_generation")? })
    };
    let texts = |key: &str| -> Vec<String> {
        let list = document.get(key).and_then(|list| list.as_array());
        list.into_iter().flatten().filter_map(|text| Some(text.as_str()?.to_owned())).collect()
    };
    Record {
        generation: number("generation"),
        started_at: number("started_at"),
        seen: seen(),
        undone_told: texts("undone_told"),
        left_out_told: texts("left_out_told"),
        given_up: texts("given_up"),
        other_told: document.get("other_save_told").and_then(|told| told.as_bool()).unwrap_or(false),
    }
}

fn put_record(document: &mut DocumentMut, record: &Record) {
    let mut put = |key: &str, number: Option<u64>| match number.and_then(|number| i64::try_from(number).ok()) {
        Some(number) => document[key] = value(number),
        None => {
            document.remove(key);
        }
    };
    put("generation", record.generation);
    put("started_at", record.started_at);
    put("seen_generation", record.seen.map(|seen| seen.generation));
    put("seen_started_at", record.seen.map(|seen| seen.started_at));
    put("seen_revision", record.seen.map(|seen| seen.revision));
    for (key, list) in [("undone_told", &record.undone_told), ("left_out_told", &record.left_out_told), ("given_up", &record.given_up)] {
        if list.is_empty() {
            document.remove(key);
        } else {
            document[key] = value(list.iter().collect::<Array>());
        }
    }
    if record.other_told {
        document["other_save_told"] = value(true);
    } else {
        document.remove("other_save_told");
    }
}

/// Writes `record` in the save `folder` of `account`, when it is not the one there.
pub fn write_record(folder: &Path, account: u64, record: &Record) -> io::Result<()> {
    check_owner(folder, account)?;
    if record_of(folder) == *record {
        return Ok(());
    }
    edit(folder, |document| put_record(document, record))
}

/// Writes in one step that the save `folder` goes with the account's progress as it is at `now`.
pub fn confirm(folder: &Path, account: u64, now: Moment) -> io::Result<()> {
    check_owner(folder, account)?;
    let (generation, started_at) = (Some(now.generation), Some(now.started_at));
    let record = Record { generation, started_at, seen: Some(now), given_up: Vec::new(), ..record_of(folder) };
    edit(folder, |document| {
        document["ownership"] = value("confirmed");
        put_record(document, &record);
    })
}

/// Whether `account` can leave its save here for another account: its progress is not in the account nor
/// on its way, and no other save waits for an owner, which would then be two.
pub fn can_hand_over(root: &Path, account: u64) -> io::Result<bool> {
    let saves = saves_in(root)?;
    let Some(own) = save_of(&saves, Some(account)) else {
        return Ok(false);
    };
    Ok(own.owner == Owner::Account { id: account, confirmed: false }
        && start_of(&own.folder, account)?.is_none()
        && holds_files(own)
        && !saves.iter().any(|save| save.owner == Owner::Nobody && holds_files(save)))
}

/// Leaves `account`'s save here with no owner, for another account, and gives it a new one. Cut in the
/// middle, the account still has the save it had: the new one comes after it, and of two the first is
/// played. Only with the game closed.
pub fn hand_over(root: &Path, account: u64) -> io::Result<()> {
    if !can_hand_over(root, account)? {
        return Err(io::Error::other("the save cannot be left for another account"));
    }
    let saves = saves_in(root)?;
    let own = save_of(&saves, Some(account)).ok_or_else(|| io::Error::other("the account has no save here"))?;
    // An empty save of nobody's before this one would be found first by whoever comes next.
    for save in saves.iter().take_while(|save| save.folder != own.folder).filter(|save| save.owner == Owner::Nobody) {
        edit(&save.folder, set_left)?;
    }
    // The new one of an earlier try that was cut serves.
    let made = saves.iter().skip_while(|save| save.folder != own.folder).skip(1);
    let next = match made.filter(|save| matches!(save.owner, Owner::Account { id, .. } if id == account)).find(|save| !holds_files(save)) {
        Some(save) => save.folder.clone(),
        None => new_folder(root)?,
    };
    mark(&next, account, false)?;
    // The player leaves it on purpose: there is nothing to tell them of it.
    tell_other(&next, account)?;
    // The records of Horde and Beast go with the save, as all it holds does, and so do the marks that say
    // which are its own.
    let record = Record { given_up: record_of(&own.folder).given_up, ..Record::default() };
    edit(&own.folder, |document| {
        document.remove("account");
        document.remove("ownership");
        put_record(document, &record);
    })
}

/// Says that the save is nobody's and that nobody plays it.
fn set_left(document: &mut DocumentMut) {
    document["account"] = value(0);
    document["ownership"] = value("left");
    put_record(document, &Record::default());
}

/// Keeps the saves of `account`, which was deleted, apart: nobody's, and played by nobody. Its id goes from
/// the launcher's files in them. The runtime's own of what was sent (`azura-save/sends`) stay as they are,
/// with the id, on this computer: they may be all there is of what was not sent.
pub fn leave(root: &Path, account: u64) -> io::Result<()> {
    for save in saves_in(root)? {
        if matches!(save.owner, Owner::Account { id, .. } if id == account) {
            edit(&save.folder, set_left)?;
            remove_start(&save.folder)?;
            remove_answer(&save.folder)?;
        }
    }
    Ok(())
}

/// Writes in the save `folder` that it is `account`'s. It is refused when the save is another
/// account's or its owner is unknown. What else `save.toml` holds is kept: the runtime has keys there.
pub fn mark(folder: &Path, account: u64, confirmed: bool) -> io::Result<()> {
    match owner_of(folder) {
        Owner::Nobody => {}
        Owner::Account { id, .. } if id == account => {}
        _ => return Err(io::Error::other(format!("{}: the save is not this account's", folder.display()))),
    }
    let account = i64::try_from(account).map_err(io::Error::other)?;
    edit(folder, |document| {
        document["account"] = value(account);
        document["ownership"] = value(if confirmed { "confirmed" } else { "provisional" });
    })
}

/// Changes `save.toml` in the save `folder` in one step, keeping what `change` leaves alone.
fn edit(folder: &Path, change: impl FnOnce(&mut DocumentMut)) -> io::Result<()> {
    let path = save_files::within(folder, OWNER_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let mut document: DocumentMut = text.parse().map_err(io::Error::other)?;
    document["format"] = value(OWNER_FORMAT);
    change(&mut document);
    if !document.contains_key("made_at") {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        document["made_at"] = value(now);
    }
    fs::create_dir_all(folder.join(save_files::OWN_FOLDER))?;
    save_files::write_whole(&path, document.to_string().as_bytes())
}

/// An error (`save_files::is_in_use`) when a game runs on any of the saves of `root`.
pub fn none_in_use(root: &Path) -> io::Result<()> {
    for save in saves_in(root)? {
        save_files::lock(&save.folder)?;
    }
    Ok(())
}

/// Ends the replacement that was cut in any of the saves of `root` (`save_files::recover`).
pub fn recover_all(root: &Path) -> io::Result<()> {
    for save in saves_in(root)? {
        save_files::recover(&save.folder)?;
    }
    Ok(())
}

/// Whether the runtime in `runtime` opens one save per account. An older one ignores the option and
/// would play every account on the first save. Its list of settings says it.
pub fn supported(runtime: &Path) -> bool {
    settings_of(runtime).contains("save_account")
}

/// Whether the runtime in `runtime` puts the account's progress in the save and sends what is earned.
/// Without that nothing of the progress may be shown, asked or sent: a save emptied for the account's
/// would stay empty. The setting itself has to be in the list, commented out or not: a sentence that
/// names it is not enough.
pub fn keeps_progress(runtime: &Path) -> bool {
    supported(runtime) && has_setting(runtime, "account_progress")
}

/// The argument that has the game keep the account's progress. `None` for a runtime that does not know the
/// setting.
pub fn progress_argument(runtime: &Path) -> Option<&'static str> {
    keeps_progress(runtime).then_some("--account_progress=true")
}

/// Whether the runtime's list of settings has a line for `name`, commented out or not.
fn has_setting(runtime: &Path, name: &str) -> bool {
    settings_of(runtime).lines().any(|line| {
        let line = line.trim_start_matches(|c: char| c == '#' || c.is_whitespace());
        line.strip_prefix(name).is_some_and(|rest| rest.trim_start().starts_with('='))
    })
}

/// The build that writes the progress, for the service. With a runtime from a release kit, one whose
/// settings name a release (`alboria_client = "azura/0.8.2"`), it is the version of the launcher,
/// `launcher`: a test build's kit may be the release's too, so only the launcher says which one it is.
/// With any other runtime, and always in the development launcher (`dev`), it is `<launcher>-dev`, which
/// the service does not let write in a real account.
pub fn game_version(runtime: &Path, launcher: &str, dev: bool) -> String {
    let settings = settings_of(runtime).parse::<DocumentMut>().ok();
    let client = settings.as_ref().and_then(|settings| settings.get("alboria_client")?.as_str());
    let from_kit = client.and_then(|client| client.strip_prefix("azura/")).is_some_and(is_release);
    if from_kit && !dev && is_release(launcher) { launcher.to_owned() } else { format!("{launcher}-dev") }
}

/// The argument that gives the game the same build, `game`, for what it sends itself. `None` for a
/// runtime that does not know the setting.
pub fn release_argument(runtime: &Path, game: &str) -> Option<String> {
    has_setting(runtime, "azura_release").then(|| format!("--azura_release={game}"))
}

/// Whether `version` is `x.y.z` or `x.y.z-test.N`. 0.0.0 stands for a build that is no release.
fn is_release(version: &str) -> bool {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let (release, test) = version.split_once("-test.").map_or((version, None), |(release, test)| (release, Some(test)));
    // The service takes 32 characters at most.
    version.len() <= 32 && release != "0.0.0" && release.split('.').count() == 3 && release.split('.').all(number) && test.is_none_or(number)
}

/// The runtime's list of settings, beside its executable; empty when it cannot be read.
fn settings_of(runtime: &Path) -> String {
    fs::read_to_string(runtime.join("azura.default.toml")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_files::disk::faults::{self, Fault};
    use crate::test_support::{TempFolder, example_save, files_in};

    const ANYA: u64 = 42;
    const BAIRD: u64 = 77;
    const NOW: Moment = Moment { started_at: 1_700_000_000_123, revision: 7, generation: 2 };
    const NOT_STARTED: Standing = Standing::NotStarted;
    const EMPTY_START: Standing = Standing::Started { empty_start: true };
    const STARTED: Standing = Standing::Started { empty_start: false };

    fn owner_file(folder: &Path, text: &str) {
        fs::create_dir_all(folder.join("azura-save")).unwrap();
        fs::write(folder.join(OWNER_FILE), text).unwrap();
    }

    /// An example save as launchers up to 0.8.1 leave it: with no `save.toml` and no other player.
    fn old_save(root: &Path) {
        example_save(root, "old", false);
        fs::remove_dir_all(root.join("azura-save")).unwrap();
        fs::remove_dir_all(root.join(PLAYERS)).unwrap();
    }

    /// The save `player` plays, as a path in the saves folder ("" for the first), and the option.
    fn plays(root: &Path, player: Player, standing: Option<Standing>) -> (String, String) {
        let active = active(root, player, standing).unwrap();
        (active.folder.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), active.argument())
    }

    fn is(folder: &str, argument: &str) -> (String, String) {
        (folder.to_owned(), format!("--save_account={argument}"))
    }

    #[test]
    fn save_toml_says_the_owner_or_leaves_it_unknown() {
        let anya = |confirmed| Some(Owner::Account { id: ANYA, confirmed });
        for (text, owner) in [
            ("format = 1\n", Some(Owner::Nobody)),
            ("format = 1\nmade_at = 5\njoined = [\"Anya\"]\n", Some(Owner::Nobody)),
            ("format = 1\naccount = 42\nownership = \"provisional\"\n", anya(false)),
            ("format = 1\naccount = 42\nownership = \"confirmed\"\nmade_at = 5\n", anya(true)),
            ("", None),
            ("format = 2\n", None),
            ("format = 1\naccount = 42\n", None),
            ("format = 1\naccount = 42\nownership = \"lent\"\n", None),
            ("format = 1\naccount = -42\nownership = \"confirmed\"\n", None),
            ("format = 1\naccount = \"42\"\nownership = \"confirmed\"\n", None),
            ("format = 1\naccount = 42\nowner", None),
            ("format = 1\naccount = 42\nownership = \"confirmed\"", None),
            ("format = 1\naccount = 0\nownership = \"left\"\n", Some(Owner::Left)),
            ("format = 1\naccount = 0\nownership = \"confirmed\"\n", None),
            ("format = 1\naccount = 42\nownership = \"left\"\n", None),
        ] {
            assert_eq!(owner_in(text), owner, "{text:?}");
        }
        let root = TempFolder::new("owner-unreadable");
        assert_eq!(owner_of(&root), Owner::Nobody);
        fs::create_dir_all(root.join(OWNER_FILE)).unwrap();
        assert_eq!(owner_of(&root), Owner::Unknown);
    }

    #[test]
    fn without_an_account_the_save_nobody_owns_is_played() {
        let root = TempFolder::new("play-no-account");
        assert_eq!(plays(&root, None, None), is("", "none"));
        old_save(&root);
        assert_eq!(plays(&root, None, None), is("", "none"));
        // After signing out of the account that has it, a new one, the same each time.
        mark(&root, ANYA, true).unwrap();
        assert_eq!(plays(&root, None, None), is("players/2", "none"));
        ensure(&active(&root, None, None).unwrap()).unwrap();
        owner_file(&root.join("players/3"), "format = 1\n");
        assert_eq!(plays(&root, None, None), is("players/2", "none"));
        assert_eq!(plays(&root, Some(ANYA), None), is("", "42"));
        // One that does not say whose it is is played by nobody.
        fs::remove_file(root.join("players/2").join(OWNER_FILE)).unwrap();
        assert_eq!(plays(&root, None, None), is("players/3", "none"));
    }

    /// The update of a player while the service does not answer: the old save is played, twice, as
    /// nobody's, and what the answer says is settled afterwards.
    #[test]
    fn an_old_save_waits_for_the_answer_and_is_then_settled() {
        for (answer, folder, owner) in [
            (NOT_STARTED, "", Owner::Account { id: ANYA, confirmed: false }),
            (STARTED, "players/2", Owner::Nobody),
            (EMPTY_START, "", Owner::Nobody),
        ] {
            let root = TempFolder::new("answer-later");
            old_save(&root);
            let before = files_in(&root);
            for _ in 0..2 {
                assert_eq!(plays(&root, Some(ANYA), None), is("", "none"));
                assert_eq!(files_in(&root), before, "nothing is marked");
            }
            let taken = settle(&root, ANYA, answer).unwrap();
            assert_eq!(taken, answer == NOT_STARTED);
            // While the player can still choose the old save, it is played as nobody's.
            let argument = if answer == EMPTY_START { "none" } else { "42" };
            assert_eq!(plays(&root, Some(ANYA), Some(answer)), is(folder, argument), "{answer:?}");
            assert_eq!(owner_of(&root), owner, "{answer:?}");
            // The save itself is as it was.
            let after: Vec<_> = files_in(&root).into_iter().filter(|(path, _)| path != OWNER_FILE).collect();
            assert_eq!(after, before);
        }
    }

    #[test]
    fn an_account_with_a_save_here_plays_it_whatever_the_answer() {
        let root = TempFolder::new("own-save");
        old_save(&root);
        assert!(settle(&root, ANYA, NOT_STARTED).unwrap());
        assert!(!settle(&root, ANYA, NOT_STARTED).unwrap(), "it already has it");
        mark(&root.join("players/2"), BAIRD, true).unwrap();
        owner_file(&root.join("players/3"), "format = 1\n");
        for standing in [None, Some(NOT_STARTED), Some(EMPTY_START), Some(STARTED)] {
            assert_eq!(plays(&root, Some(ANYA), standing), is("", "42"));
            assert_eq!(plays(&root, Some(BAIRD), standing), is("players/2", "77"));
            assert_eq!(plays(&root, None, standing), is("players/3", "none"));
        }
    }

    #[test]
    fn a_second_account_gets_a_save_of_its_own_once_there_is_an_answer() {
        let root = TempFolder::new("second-account");
        old_save(&root);
        settle(&root, ANYA, NOT_STARTED).unwrap();
        // With no answer nothing is made for the account: the new save has no owner.
        assert_eq!(plays(&root, Some(BAIRD), None), is("players/2", "none"));
        for standing in [NOT_STARTED, EMPTY_START, STARTED] {
            assert!(!settle(&root, BAIRD, standing).unwrap());
            assert_eq!(plays(&root, Some(BAIRD), Some(standing)), is("players/2", "77"));
        }
    }

    #[test]
    fn a_save_with_nothing_in_it_is_taken_whatever_the_answer() {
        for standing in [NOT_STARTED, EMPTY_START, STARTED] {
            let root = TempFolder::new("take-empty");
            assert!(settle(&root, ANYA, standing).unwrap());
            assert_eq!(plays(&root, Some(ANYA), Some(standing)), is("", "42"));
        }
    }

    #[test]
    fn a_save_whose_owner_is_unknown_is_given_to_nobody() {
        for text in ["format = 1\naccount = ", "format = 2\n"] {
            let root = TempFolder::new("unknown-owner");
            old_save(&root);
            owner_file(&root, text);
            let before = files_in(&root);
            for standing in [NOT_STARTED, EMPTY_START, STARTED] {
                assert!(!settle(&root, ANYA, standing).unwrap());
                assert_eq!(plays(&root, Some(ANYA), Some(standing)), is("players/2", "42"));
            }
            assert_eq!(plays(&root, Some(ANYA), None), is("players/2", "none"));
            assert_eq!(plays(&root, None, None), is("players/2", "none"));
            assert!(mark(&root, ANYA, true).is_err());
            assert_eq!(files_in(&root), before);
        }
    }

    #[test]
    fn a_players_folder_that_cannot_be_read_stops_the_choice() {
        let root = TempFolder::new("players-unreadable");
        old_save(&root);
        fs::write(root.join(PLAYERS), "not a folder").unwrap();
        assert!(active(&root, Some(ANYA), Some(STARTED)).is_err());
        assert!(settle(&root, ANYA, NOT_STARTED).is_err());
        assert_eq!(owner_of(&root), Owner::Nobody);
    }

    #[test]
    fn only_numbered_folders_are_saves() {
        let root = TempFolder::new("numbered");
        for name in ["10", "2", "1", "0", "02", "x", "3.bak", "-4"] {
            fs::create_dir_all(root.join(PLAYERS).join(name)).unwrap();
        }
        fs::write(root.join(PLAYERS).join("5"), "a file").unwrap();
        let names: Vec<_> = numbered(&root).unwrap().into_iter().map(|(number, _)| number).collect();
        assert_eq!(names, [2, 10]);
        assert!(new_folder(&root).unwrap().ends_with("players/11"));
    }

    #[test]
    fn marking_keeps_the_keys_of_the_runtime_and_never_changes_owner() {
        let root = TempFolder::new("mark");
        owner_file(&root, "format = 1\nmade_at = 5\n\n[joined]\nAnya = \"abc\" # hash\n");
        mark(&root, ANYA, false).unwrap();
        mark(&root, ANYA, true).unwrap();
        let text = fs::read_to_string(root.join(OWNER_FILE)).unwrap();
        assert!(text.contains("made_at = 5") && text.contains("[joined]\nAnya = \"abc\" # hash"), "{text}");
        assert_eq!(owner_in(&text), Some(Owner::Account { id: ANYA, confirmed: true }));
        assert!(mark(&root, BAIRD, true).is_err());
        assert_eq!(fs::read_to_string(root.join(OWNER_FILE)).unwrap(), text);
    }

    #[test]
    fn a_mark_that_fails_at_any_step_leaves_the_owner_there_was() {
        for step in 0..2 {
            let root = TempFolder::new("mark-fault");
            owner_file(&root, "format = 1\nmade_at = 5\n");
            let (result, reached) = faults::with(step, Fault::Cut, || mark(&root, ANYA, false));
            assert!(reached && result.is_err(), "step {step}");
            assert_eq!(fs::read_to_string(root.join(OWNER_FILE)).unwrap(), "format = 1\nmade_at = 5\n");
        }
    }

    #[test]
    fn the_later_moment_is_told_by_when_its_generation_started() {
        let moment = |generation, started_at, revision| Moment { started_at, revision, generation };
        // A lower number that started later is the later one, whatever the revisions.
        assert!(moment(1, 2000, 1) > moment(5, 1000, 90));
        assert!(moment(2, 2000, 1) > moment(2, 1000, 90) && moment(2, 1000, 8) > moment(2, 1000, 7));
        assert_ne!(moment(2, 1000, 7), moment(2, 2000, 7));
    }

    #[test]
    fn the_record_is_one_line_for_each_key_before_any_table() {
        let root = TempFolder::new("record");
        owner_file(&root, "format = 1\nmade_at = 5\njoined = [\"Anya\"]\n\n[other]\nkey = 1\n");
        mark(&root, ANYA, false).unwrap();
        confirm(&root, ANYA, NOW).unwrap();
        let record = Record {
            undone_told: (0..40).map(|sequence| format!("stream/{sequence}")).collect(),
            left_out_told: (40..80).map(|sequence| format!("stream/{sequence}")).collect(),
            given_up: vec!["a stream".into()],
            other_told: true,
            ..record_of(&root)
        };
        assert_eq!((record.generation, record.started_at, record.seen), (Some(2), Some(1_700_000_000_123), Some(NOW)));
        write_record(&root, ANYA, &record).unwrap();
        assert_eq!((record_of(&root), owner_of(&root)), (record, Owner::Account { id: ANYA, confirmed: true }));
        // The runtime reads it a line at a time.
        let text = fs::read_to_string(root.join(OWNER_FILE)).unwrap();
        let top = text.split("\n[").next().unwrap();
        assert!(top.lines().filter(|line| !line.trim().is_empty()).all(|line| line.contains(" = ")), "{text}");
        assert!(text.ends_with('\n') && text.contains("joined = [\"Anya\"]") && text.contains("[other]\nkey = 1"), "{text}");
        assert!(write_record(&root, BAIRD, &Record::default()).is_err());
        assert!(confirm(&root, BAIRD, NOW).is_err());
        assert_eq!(fs::read_to_string(root.join(OWNER_FILE)).unwrap(), text);
    }

    #[test]
    fn a_record_without_values_left_out_is_read_and_written_as_it_was() {
        let root = TempFolder::new("record-no-left-out");
        let text = "format = 1\naccount = 42\nownership = \"confirmed\"\nmade_at = 5\nundone_told = [\"a/3\"]\n";
        owner_file(&root, text);
        let record = record_of(&root);
        assert_eq!((&record.undone_told, &record.left_out_told), (&vec!["a/3".to_owned()], &Vec::new()));
        write_record(&root, 42, &Record { other_told: true, ..record.clone() }).unwrap();
        assert_eq!(fs::read_to_string(root.join(OWNER_FILE)).unwrap(), format!("{text}other_save_told = true\n"));
        // With some, only its own line is added, and it goes with the last of them.
        write_record(&root, 42, &Record { left_out_told: vec!["a/7".into()], ..record.clone() }).unwrap();
        assert_eq!(fs::read_to_string(root.join(OWNER_FILE)).unwrap(), format!("{text}left_out_told = [\"a/7\"]\n"));
        write_record(&root, 42, &record).unwrap();
        assert_eq!(fs::read_to_string(root.join(OWNER_FILE)).unwrap(), text);
    }

    #[test]
    fn a_start_cut_at_any_step_leaves_its_stream_known_before_the_runtime_can_see_it() {
        let start = |stream: &str| Start::new(ANYA, json!({ "request": "r", "stream": stream, "table": 2, "empty": false }), None, None);
        for step in 0.. {
            let root = TempFolder::new("start-cut");
            mark(&root, ANYA, false).unwrap();
            write_start(&root, &start("first")).unwrap();
            let (result, reached) = faults::with(step, Fault::Cut, || write_start(&root, &start("second")));
            let base: Value = serde_json::from_slice(&fs::read(root.join(BASE_FILE)).unwrap()).unwrap();
            let known = unanswered_streams(&root, ANYA).unwrap();
            assert!(known.iter().any(|stream| base["stream"] == stream.as_str()) && known.contains(&"first".to_owned()), "step {step}: {known:?}");
            if !reached {
                result.unwrap();
                assert_eq!(known, ["first", "second"]);
                assert!(step > 3, "{step}");
                break;
            }
        }
        // Once the save goes with a progress there is none.
        let root = TempFolder::new("start-over");
        mark(&root, ANYA, false).unwrap();
        write_start(&root, &start("first")).unwrap();
        confirm(&root, ANYA, NOW).unwrap();
        end_start(&root).unwrap();
        assert!(unanswered_streams(&root, ANYA).unwrap().is_empty());
    }

    #[test]
    fn a_start_is_only_of_its_account_and_its_format() {
        let root = TempFolder::new("start-file");
        let start = Start::new(ANYA, json!({ "request": "r", "stream": "s", "table": 2, "empty": false, "values": { "persistent": { "527": 4 } } }), None, None);
        assert!(write_start(&root, &start).is_err(), "nobody's save");
        mark(&root, ANYA, false).unwrap();
        write_start(&root, &start).unwrap();
        assert_eq!(start_of(&root, ANYA).unwrap(), Some(start));
        assert_eq!(start_of(&root, BAIRD).unwrap(), None);
        let base: Value = serde_json::from_str(&fs::read_to_string(root.join(BASE_FILE)).unwrap()).unwrap();
        assert_eq!((&base["account"], &base["values"]["persistent"]["527"]), (&json!(42), &json!(4)));
        fs::write(root.join(START_FILE), "{\"format\":2,\"account\":42,\"body\":null,\"generation\":1,\"copy\":null}").unwrap();
        assert!(start_of(&root, ANYA).is_err());
    }

    #[test]
    fn a_hand_over_cut_at_any_step_leaves_the_account_a_save() {
        for step in 0.. {
            let root = TempFolder::new("hand-over");
            old_save(&root);
            mark(&root, ANYA, false).unwrap();
            let (result, reached) = faults::with(step, Fault::Cut, || hand_over(&root, ANYA));
            let folder = plays(&root, Some(ANYA), None).0;
            if !reached {
                assert_eq!((result.is_ok(), owner_of(&root), folder.as_str()), (true, Owner::Nobody, "players/2"));
                break;
            }
            assert_eq!((owner_of(&root), folder.as_str()), (Owner::Account { id: ANYA, confirmed: false }, ""), "step {step}");
        }
    }

    #[test]
    fn the_save_nobody_owns_is_the_one_opened_with_no_account() {
        let root = TempFolder::new("nobodys");
        // An empty one is nothing to play nor to tell of.
        assert_eq!(nobodys(&root).unwrap(), None);
        old_save(&root);
        ensure(&active(&root, Some(ANYA), Some(STARTED)).unwrap()).unwrap();
        let other = nobodys(&root).unwrap().unwrap();
        assert_eq!((other.folder.as_path(), other.argument().as_str()), (&*root, "--save_account=none"));
        assert_eq!(other, active(&root, None, None).unwrap());
        // Once another account takes it, it is nobody's no more.
        mark(&root, BAIRD, false).unwrap();
        assert_eq!(nobodys(&root).unwrap(), None);
    }

    #[test]
    fn each_accounts_save_remembers_on_its_own_that_the_other_was_told() {
        let root = TempFolder::new("told");
        old_save(&root);
        let folders = [(ANYA, "players/2"), (BAIRD, "players/3")].map(|(account, folder)| (account, root.join(folder)));
        for (account, folder) in &folders {
            mark(folder, *account, true).unwrap();
            confirm(folder, *account, NOW).unwrap();
        }
        let [(_, anyas), (_, bairds)] = &folders;
        tell_other_of(&root, ANYA).unwrap();
        assert!(record_of(anyas).other_told && !record_of(bairds).other_told);
        // It stays through a later progress, and nothing else of the record changes.
        assert_eq!(record_of(anyas), Record { other_told: true, ..record_of(bairds) });
        confirm(anyas, ANYA, Moment { revision: 8, ..NOW }).unwrap();
        assert!(record_of(anyas).other_told);
        // An account with no save here has nowhere to note it, and nobody's save is not touched.
        tell_other_of(&root, 5).unwrap();
        assert!(!root.join(OWNER_FILE).exists());
    }

    #[test]
    fn a_new_save_is_made_with_its_owner() {
        let root = TempFolder::new("ensure");
        old_save(&root);
        ensure(&active(&root, Some(ANYA), Some(STARTED)).unwrap()).unwrap();
        assert_eq!(plays(&root, Some(ANYA), None), is("players/2", "42"));
        // The save nobody owns stays so when an account plays it for now.
        ensure(&active(&root, Some(BAIRD), None).unwrap()).unwrap();
        assert_eq!(owner_of(&root), Owner::Nobody);
    }

    #[test]
    fn saves_moved_over_anothers_do_not_become_theirs() {
        let (from, to) = (TempFolder::new("move-from"), TempFolder::new("move-to"));
        old_save(&from);
        old_save(&to);
        mark(&to, BAIRD, true).unwrap();
        old_save(&to.join("players/2"));
        mark(&to.join("players/2"), ANYA, true).unwrap();
        crate::saves::move_saves(&from, &to, true).unwrap();
        let owners: Vec<_> = saves_in(&to).unwrap().into_iter().map(|save| save.owner).collect();
        assert_eq!(owners, [Owner::Nobody]);
    }

    #[test]
    fn a_hand_over_that_is_cut_leaves_the_account_its_save() {
        let mut cuts = 0;
        for step in 0.. {
            // The account's save is not the first one, which is empty and nobody's.
            let root = TempFolder::new("hand-over-second");
            let own = root.join("players/2");
            old_save(&own);
            mark(&own, ANYA, false).unwrap();
            let (result, reached) = faults::with(step, Fault::Cut, || hand_over(&root, ANYA));
            let plays = active(&root, Some(ANYA), Some(NOT_STARTED)).unwrap().folder;
            if !reached {
                result.unwrap();
                // Whoever comes next finds the save that was left, and not the empty one.
                assert_ne!(plays, own);
                assert_eq!(active(&root, Some(BAIRD), Some(NOT_STARTED)).unwrap().folder, own);
                break;
            }
            assert_eq!(plays, own, "step {step}");
            cuts += 1;
        }
        assert!(cuts > 4, "{cuts}");
    }

    #[test]
    fn without_the_progress_each_account_still_gets_a_save() {
        let root = TempFolder::new("settle-here");
        old_save(&root);
        for _ in 0..2 {
            settle_here(&root, ANYA).unwrap();
            settle_here(&root, BAIRD).unwrap();
        }
        let owners: Vec<_> = saves_in(&root).unwrap().into_iter().map(|save| save.owner).collect();
        assert_eq!(owners, [ANYA, BAIRD].map(|id| Owner::Account { id, confirmed: false }));
    }

    #[test]
    fn a_runtime_without_the_option_is_told_apart() {
        let runtime = TempFolder::new("runtime-option");
        assert!(!supported(&runtime));
        fs::write(runtime.join("azura.default.toml"), "# user_content_root = \"\"\n").unwrap();
        assert!(!supported(&runtime));
        fs::write(runtime.join("azura.default.toml"), "# save_account = \"\"\n").unwrap();
        assert!(supported(&runtime) && !keeps_progress(&runtime));
        // The progress has a setting of its own, and a sentence about it is not one.
        fs::write(runtime.join("azura.default.toml"), "# account_progress comes later\n# save_account = \"\"\n").unwrap();
        assert!(!keeps_progress(&runtime));
        for line in ["account_progress = true", "# account_progress = true"] {
            fs::write(runtime.join("azura.default.toml"), format!("# save_account = \"\"\n{line}\n")).unwrap();
            assert!(keeps_progress(&runtime), "{line}");
        }
        fs::write(runtime.join("azura.default.toml"), "account_progress = true\n").unwrap();
        assert!(!keeps_progress(&runtime));
    }

    #[test]
    fn the_build_is_the_launchers_with_a_kit_and_a_development_one_otherwise() {
        let runtime = TempFolder::new("runtime-build");
        let settings = |text: &str| fs::write(runtime.join("azura.default.toml"), text).unwrap();
        assert_eq!(game_version(&runtime, "0.8.2", false), "0.8.2-dev");
        // The same kit in a test build and, promoted, in the release.
        settings("# Online play\nalboria_client = \"azura/0.8.2\"\n");
        for launcher in ["0.8.2-test.3", "0.8.2"] {
            assert_eq!(game_version(&runtime, launcher, false), launcher);
            assert_eq!(game_version(&runtime, launcher, true), format!("{launcher}-dev"));
        }
        // A launcher may carry the kit of an earlier release.
        assert_eq!(game_version(&runtime, "0.8.3", false), "0.8.3");
        // A launcher whose version is no release says so.
        assert_eq!(game_version(&runtime, "0.0.0", false), "0.0.0-dev");
        let lines = ["0.0.0", "", "0.8", "0.8.2-dev", "0.8.2-test.", "0.8.2-2", "0.8.x", "0.8.2 "];
        let lines = lines.map(|client| format!("alboria_client = \"azura/{client}\""));
        let others = ["alboria_client = \"0.8.2\"", "alboria_client = 8", "# alboria_client = \"azura/0.8.2\"", "alboria_client = \"azura/0.8.2", ""];
        for line in lines.iter().map(String::as_str).chain(others) {
            settings(line);
            assert_eq!(game_version(&runtime, "0.8.2", false), "0.8.2-dev", "{line}");
        }
    }

    #[test]
    fn only_a_runtime_that_knows_the_setting_is_given_the_build() {
        let runtime = TempFolder::new("runtime-release");
        let given = |game| release_argument(&runtime, game);
        assert_eq!(given("0.8.2"), None);
        for text in ["alboria_client = \"azura/0.8.2\"\n", "# azura_release comes from the launcher\n", "azura_release_notes = \"\"\n"] {
            fs::write(runtime.join("azura.default.toml"), text).unwrap();
            assert_eq!(given("0.8.2"), None, "{text}");
        }
        for text in ["azura_release = \"\"\n", "# azura_release = \"\"\n"] {
            fs::write(runtime.join("azura.default.toml"), text).unwrap();
            for game in ["0.8.2", "0.8.2-test.3", "0.8.2-dev"] {
                assert_eq!(given(game), Some(format!("--azura_release={game}")));
            }
        }
    }

    #[test]
    fn a_test_build_a_release_and_a_game_of_another_version_say_the_launchers_version() {
        let runtime = TempFolder::new("runtime-versions");
        let given = |settings: &str, launcher: &str, dev: bool| {
            fs::write(runtime.join("azura.default.toml"), settings).unwrap();
            release_argument(&runtime, &game_version(&runtime, launcher, dev))
        };
        // A kit names the release it was made for, a test build's too (0.8.2-test.1 is stamped as 0.8.2).
        let kit = |version: &str| format!("alboria_client = \"azura/{version}\"\n# save_account = \"\"\n# account_progress = false\n# azura_release = \"\"\n");
        let says = |version: &str| Some(format!("--azura_release={version}"));
        assert_eq!(given(&kit("0.8.2"), "0.8.2-test.1", false), says("0.8.2-test.1"));
        assert_eq!(given(&kit("0.8.2"), "0.8.2", false), says("0.8.2"));
        // A game installed by another launcher: the one that starts it counts.
        assert_eq!(given(&kit("0.8.2"), "0.8.3", false), says("0.8.3"));
        assert_eq!(given(&kit("0.8.3"), "0.8.2", false), says("0.8.2"));
        // One from before the setting is told nothing, whatever the launcher.
        for launcher in ["0.8.2-test.1", "0.8.2"] {
            assert_eq!(given("alboria_client = \"azura/0.8.1\"\n", launcher, false), None);
        }
        // Only a game built from a checkout, and the development launcher, say a build that is refused.
        assert_eq!(given(&kit("0.0.0"), "0.8.2", false), says("0.8.2-dev"));
        assert_eq!(given(&kit("0.8.2"), "0.8.2", true), says("0.8.2-dev"));
    }

    #[test]
    fn only_a_runtime_that_knows_the_setting_is_told_to_keep_the_progress() {
        let runtime = TempFolder::new("runtime-progress");
        assert_eq!(progress_argument(&runtime), None);
        for text in ["# save_account = \"\"\n", "account_progress = false\n", "# save_account = \"\"\n# account_progress is new\n"] {
            fs::write(runtime.join("azura.default.toml"), text).unwrap();
            assert_eq!(progress_argument(&runtime), None, "{text}");
        }
        fs::write(runtime.join("azura.default.toml"), "# save_account = \"\"\n# account_progress = false\n").unwrap();
        assert_eq!(progress_argument(&runtime), Some("--account_progress=true"));
    }

    /// The save of `account` in `root`, and an answer about its progress.
    fn answered(root: &Path, account: u64, revision: u64) -> (Active, Answer) {
        let active = active(root, Some(account), Some(Standing::Started { empty_start: false })).unwrap();
        let said = json!({ "state": "started", "revision": revision, "of a later service": [1.5, null] });
        (active, Answer { account, stream: Some("a-stream".into()), said: Said::Answer(said) })
    }

    #[test]
    fn the_whole_answer_is_in_the_save_as_the_game_starts_and_no_older_one() {
        let root = TempFolder::new("answer");
        old_save(&root);
        mark(&root, ANYA, true).unwrap();
        let path = root.join(ANSWER_FILE);
        let there = || -> Value { serde_json::from_slice(&fs::read(&path).unwrap()).unwrap() };
        for revision in [1, 2] {
            let (active, answer) = answered(&root, ANYA, revision);
            assert!(put_answer(&active, Some(&answer)).unwrap());
            let expected = json!({ "state": "started", "revision": revision, "of a later service": [1.5, null] });
            assert_eq!(there(), json!({ "format": 1, "account": ANYA, "stream": "a-stream", "answer": expected }));
            // Without a stream none is named.
            put_answer(&active, Some(&Answer { stream: None, ..answer })).unwrap();
            assert_eq!(there(), json!({ "format": 1, "account": ANYA, "answer": expected }));
        }
        let (active, answer) = answered(&root, ANYA, 2);
        assert!(put_answer(&active, Some(&Answer { said: Said::NotFound, ..answer })).unwrap());
        assert_eq!(there(), json!({ "format": 1, "account": ANYA, "status": 404 }));
        assert!(!root.join("azura-save/answered.json.tmp").exists());
        let (active, answer) = answered(&root, ANYA, 3);
        assert!(!put_answer(&active, None).unwrap() && !path.exists());
        assert!(!put_answer(&active, None).unwrap(), "with none there it is the same");
        // Nor when the new one cannot be written.
        for step in 0..2 {
            put_answer(&active, Some(&answer)).unwrap();
            let (put, reached) = faults::with(step, Fault::Once, || put_answer(&active, Some(&answer)));
            assert!(put.is_err() && reached && !path.exists(), "step {step}");
        }
    }

    #[test]
    fn the_stream_is_the_one_of_the_progress_that_the_save_goes_with() {
        let root = TempFolder::new("stream");
        old_save(&root);
        assert_eq!(stream_of(&root), None);
        mark(&root, ANYA, false).unwrap();
        confirm(&root, ANYA, Moment { started_at: 2000, revision: 1, generation: 2 }).unwrap();
        assert_eq!(stream_of(&root), None);
        let file = |started_at: u64| root.join(format!("azura-save/sends/{started_at}/state.json"));
        let state = |stream: Value| json!({ "format": 1, "stream": stream, "streams": {} });
        save_files::write_kept(&file(1000), &state(json!("of an earlier one")));
        assert_eq!(stream_of(&root), None);
        save_files::write_kept(&file(2000), &state(json!("this one")));
        let bytes = fs::read(file(2000)).unwrap();
        assert_eq!(stream_of(&root).as_deref(), Some("this one"));
        assert_eq!(fs::read(file(2000)).unwrap(), bytes, "it is only read");
        // Nothing of a file that is not whole is trusted.
        fs::write(file(2000), String::from_utf8(bytes.clone()).unwrap().replace("this one", "that one")).unwrap();
        assert_eq!(stream_of(&root), None);
        fs::write(file(2000), &bytes[65..]).unwrap();
        assert_eq!(stream_of(&root), None, "without its first line");
        for other in [state(json!("")), state(json!(5)), json!({ "format": 1 }), json!({ "format": 2, "stream": "newer" }), json!([])] {
            save_files::write_kept(&file(2000), &other);
            assert_eq!(stream_of(&root), None, "{other}");
        }
    }

    #[test]
    fn an_answer_is_only_put_in_the_save_that_goes_with_its_progress() {
        let root = TempFolder::new("answer-whose");
        old_save(&root);
        mark(&root, ANYA, false).unwrap();
        let path = root.join(ANSWER_FILE);
        let (provisional, answer) = answered(&root, ANYA, 1);
        assert!(!provisional.goes_with(ANYA) && !put_answer(&provisional, Some(&answer)).unwrap());
        mark(&root, ANYA, true).unwrap();
        let (active, answer) = answered(&root, ANYA, 1);
        // The player changed accounts while the service answered.
        assert!(!put_answer(&active, Some(&Answer { account: BAIRD, ..answer.clone() })).unwrap() && !path.exists());
        // While a game runs on the save nothing changes.
        assert!(put_answer(&active, Some(&answer)).unwrap());
        fs::write(root.join("azura-save/in-use.lock"), "").unwrap();
        let game = fs::File::open(root.join("azura-save/in-use.lock")).unwrap();
        game.lock().unwrap();
        assert!(save_files::is_in_use(&put_answer(&active, None).unwrap_err()) && path.exists());
        drop(game);
        // An account that was deleted leaves none in its save, nor part of one, since it names it.
        fs::write(root.join("azura-save/answered.json.tmp"), "{\"account\":42").unwrap();
        leave(&root, ANYA).unwrap();
        assert!(!path.exists() && !root.join("azura-save/answered.json.tmp").exists());
    }
}
