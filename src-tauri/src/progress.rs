//! The progress an account keeps in Alboria (`/v1/azura/progress`), beside the save on this computer.
//!
//! An account has one common progress. It starts once, from a save the player chooses, and every
//! computer goes on from it. This module works out what there is to do (`Case`) from what the service
//! says, whose the save is (`save_accounts.rs`) and what the save holds, which only the runtime can
//! read (`azura --read_save=<folder>`, one line of JSON).
//!
//! An answer that is missing, is an error or is not understood is never "the account has nothing", and
//! a save that could not be read is never an empty one. Both leave `Case::Unknown` or
//! `Case::Unreadable`, with which nothing is sent and nothing is replaced.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::alboria::AlboriaError;
use crate::save_accounts::{Moment, Owner, Said, Standing};
use crate::save_files::{self, Print};
use crate::wave_records;

/// How long the start of the game waits, at most, for how the account's progress is, signing in included.
pub const PLAY_WAIT: Duration = Duration::from_secs(3);

/// The route that says how the account's progress is and, with the name of the `stream` that this save's
/// sends go in, how far the service has taken it.
pub fn state_route(stream: Option<&str>) -> String {
    let Some(stream) = stream else {
        return ROUTE.to_owned();
    };
    let mut route = format!("{ROUTE}?stream=");
    for byte in stream.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            route.push(char::from(byte));
        } else {
            route.push_str(&format!("%{byte:02X}"));
        }
    }
    route
}

/// What the service says to `request`, about an account's progress, for the game that is about to start: its
/// answer, or that it has no such thing (404), and only within `limit`. Anything else is `None`, at once when
/// the request fails: the game starts without it, and asks by itself. The log never has who asks nor for what.
pub async fn answer_for_play(limit: Duration, request: impl Future<Output = Result<Value, AlboriaError>>) -> Option<Said> {
    let asked = Instant::now();
    let said = match tokio::time::timeout(limit, request).await {
        Ok(Ok(answer)) if answer.is_object() => Said::Answer(answer),
        Ok(Ok(_)) => {
            log::info!("The game starts without the account's progress: the answer cannot be read");
            return None;
        }
        Ok(Err(error)) if error.status == 404 => Said::NotFound,
        Ok(Err(error)) => {
            log::info!("The game starts without the account's progress: {} {}", error.status, error.error);
            return None;
        }
        Err(_) => {
            log::info!("The game starts without the account's progress: no answer in {} s", limit.as_secs_f32());
            return None;
        }
    };
    let status = if said == Said::NotFound { 404 } else { 200 };
    log::info!("The account's progress was answered in {} ms: {status}", asked.elapsed().as_millis());
    Some(said)
}

/// The route of the account's progress: read, and started or reset under it.
pub const ROUTE: &str = "/v1/azura/progress";
pub const START_ROUTE: &str = "/v1/azura/progress/start";
pub const RESET_ROUTE: &str = "/v1/azura/progress/reset";
/// Takes a whole copy of the save, with PUT.
pub const COPY_ROUTE: &str = "/v1/azura/progress/copy";

/// The files of a whole copy that have the same name for everybody: where each is in a save, and what
/// the service calls it. It takes no other but the profile's. The finds are not here: their file names
/// the account and the installation, and they have a route of their own.
const COPY_FILES: [(&str, &str); 4] = [
    ("B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat/PlayerStorage.dat", "PlayerStorage.dat"),
    ("achievements/4D5308AB.toml", "achievements/4D5308AB.toml"),
    ("achievements/4D5308AB-raams-shadow.txt", "achievements/4D5308AB-raams-shadow.txt"),
    ("achievements/4D5308AB-packs.txt", "achievements/4D5308AB-packs.txt"),
];
/// The files of player 1's profile, sent as `profile/<name>`.
const PROFILE_FILES: [&str; 3] = ["63E83FFF", "63E83FFE", "63E83FFD"];
const FIRST_SEAT: &str = "4D5308AB/player/1";
/// The largest copy the service takes, its files together.
const COPY_MAX_BYTES: usize = 256 * 1024;

/// The format of the runtime's answer this launcher reads.
const READ_FORMAT: u64 = 1;
/// How long the runtime may take to read a save before it is stopped.
const READ_TIMEOUT: Duration = Duration::from_secs(20);
/// The game's stores in a save's values.
const STORES: [&str; 3] = ["persistent", "profile", "extras"];

/// The values that do not only grow, by store and id, from the table that the runtime and the service
/// share: those that join bits, and those of which the lowest above 0 is the best.
const MASKS: [(&str, &[u32]); 2] = [
    (
        "profile",
        &[
            61, 62, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 87, 88, 95, 96, 140, 141, 311, 312, 313, 314,
            315, 316, 317, 318, 319, 320, 321, 322, 323, 324, 325, 326, 327,
        ],
    ),
    (
        "extras",
        &[
            1, 2, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 200, 201, 202,
            203, 204, 205, 206, 207, 208, 209,
        ],
    ),
];
const LOWEST: [(&str, u32); 1] = [("persistent", 531)];

/// Whether the value `here` of `store` and `id` adds something to what the account has, `there`.
pub fn adds(store: &str, id: &str, here: &Value, there: Option<&Value>) -> bool {
    let number = |value: &Value| value.as_f64().unwrap_or(0.0);
    let (ours, theirs) = (number(here), there.map_or(0.0, number));
    let id = id.parse::<u32>().ok();
    if MASKS.iter().any(|(of, ids)| *of == store && id.is_some_and(|id| ids.contains(&id))) {
        // The low 32 bits, whether they are written with a sign or without one.
        let bits = |value: f64| value as i64 as u32;
        return bits(ours) & !bits(theirs) != 0;
    }
    if LOWEST.iter().any(|(of, lowest)| *of == store && id == Some(*lowest)) {
        return ours > 0.0 && (theirs <= 0.0 || ours < theirs);
    }
    ours > theirs
}

/// What a save holds, as the runtime reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveState {
    Empty,
    /// The only one that may be sent.
    Progress,
    /// Part of the save is missing.
    Incomplete,
    Damaged,
}

/// Finished chapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapters {
    pub done: u64,
    pub total: u64,
}

/// The runtime's answer about a save.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SaveRead {
    format: u64,
    /// The version of the runtime's table of values.
    table: u64,
    pub state: SaveState,
    #[serde(default)]
    level: Option<u64>,
    #[serde(default)]
    chapters: Option<BTreeMap<String, Chapters>>,
    values: BTreeMap<String, Map<String, Value>>,
    achievements: Map<String, Value>,
    /// How each file is ("good", "damaged"…), as far as this launcher knows the words.
    #[serde(default)]
    files: BTreeMap<String, Value>,
    /// Whose the save is, by the runtime's own reading of it.
    #[serde(default)]
    account: Option<u64>,
    #[serde(default)]
    ownership: Option<String>,
}

/// What is wrong in a save whose files are not right, when it can be said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Trouble {
    /// Files that were there are not.
    Lost,
    /// A file is damaged and has no good copy.
    Damaged,
}

/// The answer of a stand-in for the runtime, `rest` after the format, which the runtime writes first.
#[cfg(test)]
pub(crate) fn as_printed(rest: &Value) -> String {
    format!("{{\"format\":{READ_FORMAT},{}", &rest.to_string()[1..])
}

/// How the runtime's answer starts, among the lines of its log: the save, or why it was not read.
const ANSWER_STARTS: [&str; 2] = ["{\"format\"", "{\"error\""];

/// The runtime's answer in what it printed, its last one; an error when it is not whole or not
/// understood.
pub(crate) fn read_output(output: &str) -> Result<SaveRead, String> {
    let answers = |line: &&str| ANSWER_STARTS.iter().any(|start| line.starts_with(start));
    let line = output.lines().rev().map(str::trim).find(answers).ok_or("the runtime gave no answer")?;
    let read: SaveRead = serde_json::from_str(line).map_err(|e| format!("the runtime's answer about the save: {e}"))?;
    if read.format != READ_FORMAT {
        return Err(format!("the runtime's answer about the save has format {}", read.format));
    }
    if read.values.keys().any(|store| !STORES.contains(&store.as_str())) {
        return Err("the runtime's answer about the save has values of an unknown kind".into());
    }
    Ok(read)
}

/// Reads the save in `save` with the runtime in `runtime`, which changes nothing in it. Only for a
/// runtime that knows the option (`save_accounts::supported`): an older one would start the game.
pub fn read_save(runtime: &Path, save: &Path) -> Result<SaveRead, String> {
    let executable = crate::runtime::executable_path(runtime);
    let mut child = crate::host_env::use_host_env(&mut Command::new(&executable))
        .arg(format!("--read_save={}", save.display()))
        .current_dir(runtime)
        .env(crate::achievements::MAC_BACKGROUND_APP_HINT, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", executable.display()))?;
    // Read while it runs: an answer longer than the pipe holds would otherwise never end.
    let mut stdout = child.stdout.take().ok_or("the runtime has no output")?;
    let reader = thread::spawn(move || {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut stdout, &mut text).map(|_| text)
    });
    let deadline = Instant::now() + READ_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the runtime did not read the save in {} s", READ_TIMEOUT.as_secs()));
        }
        thread::sleep(Duration::from_millis(20));
    };
    let output = reader.join().map_err(|_| "the runtime's output was lost")?.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("the runtime could not read the save (exit {:?})", status.code()));
    }
    read_output(&output)
}

/// A save's figures, as the interface shows them; what is not known is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Figures {
    pub level: Option<u64>,
    /// Of the campaign.
    pub chapters: Option<Chapters>,
    pub achievements: usize,
    /// When it was last saved or changed, in milliseconds since 1970 (UTC).
    pub saved_ms: Option<u64>,
}

impl SaveRead {
    pub fn figures(&self, saved_ms: Option<u64>) -> Figures {
        Figures {
            level: self.level,
            chapters: self.chapters.as_ref().and_then(|chapters| chapters.get("campaign").copied()),
            achievements: self.achievements.len(),
            saved_ms,
        }
    }

    /// Every value: its store, its id and how much.
    pub fn values(&self) -> impl Iterator<Item = (&str, &str, &Value)> {
        self.values.iter().flat_map(|(store, values)| values.iter().map(move |(id, value)| (store.as_str(), id.as_str(), value)))
    }

    /// The ids of its achievements.
    pub fn achievements(&self) -> impl Iterator<Item = &str> {
        self.achievements.keys().map(String::as_str)
    }

    fn has_file(&self, state: &str) -> bool {
        self.files.values().any(|file| file == state)
    }

    /// What is wrong in a save that is not right.
    pub fn trouble(&self) -> Option<Trouble> {
        if self.has_file("lost") {
            Some(Trouble::Lost)
        } else if self.has_file("damaged") {
            Some(Trouble::Damaged)
        } else {
            None
        }
    }

    /// Whether all that is wrong in the save is damage that the game mends at its next start, from its
    /// own good copy.
    pub fn mends_itself(&self) -> bool {
        self.state == SaveState::Damaged
            && self.has_file("restorable")
            && !["damaged", "ambiguous", "unreadable", "lost"].iter().any(|state| self.has_file(state))
    }

    /// Whether the runtime finds the save to be of `owner` too. One that does not say it agrees.
    pub fn agrees(&self, owner: Owner) -> bool {
        match (self.ownership.as_deref(), owner) {
            (None, _) => true,
            (Some("none"), Owner::Nobody) => self.account.is_none(),
            (Some("provisional"), Owner::Account { id, confirmed: false }) => self.account == Some(id),
            (Some("confirmed"), Owner::Account { id, confirmed: true }) => self.account == Some(id),
            _ => false,
        }
    }

    /// The body that starts the account's progress, with names of its own: from this save's values and
    /// `records` (`wave_records::for_start`), or from nothing when `empty`. `None` when that may not be sent
    /// for this save: one with no values needs records that hold something.
    pub fn start_body(&self, empty: bool, records: &[Value]) -> Result<Option<Value>, String> {
        match self.state {
            SaveState::Progress => {}
            SaveState::Empty if empty || wave_records::hold_something(records) => {}
            SaveState::Empty | SaveState::Incomplete | SaveState::Damaged => return Ok(None),
        }
        let mut body = json!({ "request": random_id()?, "stream": random_id()?, "table": self.table, "empty": empty });
        if !empty {
            body["values"] = json!(self.values);
            body["achievements"] = json!(self.achievements);
            if !records.is_empty() {
                body["records"] = json!(records);
            }
        }
        Ok(Some(body))
    }
}

/// The files of the save `save` for its first whole copy, by the service's names and in base64. The
/// profile is player 1's seat, or the folder of `gamertag` in a save that has no seats yet. `None` when
/// there is nothing to send, or more than the service takes.
pub fn copy_of(save: &Path, gamertag: &str) -> io::Result<Option<Value>> {
    let seat = save_files::within(save, FIRST_SEAT);
    let profile = if seat.is_dir() { seat } else { save_files::within(save, save_files::PROFILES).join(gamertag) };
    let common = COPY_FILES.iter().map(|(path, name)| (save_files::within(save, path), (*name).to_owned()));
    let own = PROFILE_FILES.iter().map(|name| (profile.join(name), format!("profile/{name}")));
    let (mut files, mut size) = (Map::new(), 0);
    for (path, name) in common.chain(own) {
        match fs::read(&path) {
            Ok(bytes) => {
                size += bytes.len();
                files.insert(name, json!(BASE64.encode(bytes)));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if size > COPY_MAX_BYTES {
        log::warn!("The whole copy of the save has {size} bytes, more than the service takes: it is not sent");
    }
    Ok((1..=COPY_MAX_BYTES).contains(&size).then_some(Value::Object(files)))
}

/// The account's progress as the interface shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountProgress {
    pub figures: Figures,
    pub started_ms: Option<u64>,
    /// The system of the computer it started on.
    pub started_on: String,
}

/// What `answer`, the route's or the state in a refusal, says of the account; `None` when it does not
/// say it clearly, or a progress that started does not say of which moment it is.
pub fn standing_in(answer: &Value) -> Option<Standing> {
    match answer.get("state")?.as_str()? {
        "none" => Some(Standing::NotStarted),
        "started" => {
            moment_in(answer)?;
            Some(Standing::Started { empty_start: answer.get("empty_start")?.as_bool()? })
        }
        _ => None,
    }
}

/// Which moment of the account's progress `answer` is of, once it started.
pub fn moment_in(answer: &Value) -> Option<Moment> {
    let number = |key: &str| answer.get(key)?.as_u64();
    Some(Moment { started_at: number("started_at")?, revision: number("revision")?, generation: number("generation")? })
}

/// Whether the team said that the service was put back from a copy of its own, and it still takes a save
/// in the place of the account's older progress.
pub fn takes_a_save_again(answer: &Value) -> bool {
    answer.get("restored_at").is_some_and(Value::is_number)
}

/// Whether the save `read` has something that `there` does not: the account's progress, or any other values
/// and achievements written as the service does.
pub fn has_more(read: &SaveRead, there: &Value) -> bool {
    let more = read.values().any(|(store, id, value)| {
        let known = there.get("values").and_then(|values| values.get(store)).and_then(|values| values.get(id));
        adds(store, id, value, known)
    });
    let achievements = there.get("achievements");
    more || read.achievements().any(|id| achievements.and_then(|all| all.get(id)).is_none())
}

/// The sends of the account's progress that `answer` says were taken off (`undone`) or counted again
/// after that, as `<stream>/<sequence>`. The start of the progress is one too, with the sequence 0.
pub fn undone_in(answer: &Value, undone: bool) -> Vec<String> {
    undone_where(answer, |send| send.get("undone").and_then(Value::as_bool) == Some(undone))
}

/// Those of `undone_in(answer, true)` that the service took off by itself, because they cannot be earned by
/// playing. Any other is the team's, also with a `by` that is not known.
pub fn undone_by_system(answer: &Value) -> Vec<String> {
    undone_where(answer, |send| send.get("undone").and_then(Value::as_bool) == Some(true) && send.get("by").and_then(Value::as_str) == Some("system"))
}

/// The sends that `answer` says count without some of their values (`left_out`), which cannot be earned by
/// playing, or whose values the team gave back after that, as `<stream>/<sequence>`. One can be in `undone` too.
pub fn left_out_in(answer: &Value, left_out: bool) -> Vec<String> {
    sends_where(answer, "left_out", |send| send.get("left_out").and_then(Value::as_bool) == Some(left_out))
}

/// Whether `answer` lists the sends with values left out: a service that does not know of them says nothing.
pub fn lists_left_out(answer: &Value) -> bool {
    answer.get("left_out").is_some_and(Value::is_array)
}

/// The entries of `undone` in `answer` that are as `wanted`, as `<stream>/<sequence>`.
fn undone_where(answer: &Value, wanted: impl Fn(&Value) -> bool) -> Vec<String> {
    sends_where(answer, "undone", wanted)
}

/// The sends of the list `key` in `answer` that are as `wanted`, as `<stream>/<sequence>`. What does not
/// name a send is passed over.
fn sends_where(answer: &Value, key: &str, wanted: impl Fn(&Value) -> bool) -> Vec<String> {
    let sends = answer.get(key).and_then(Value::as_array).into_iter().flatten();
    sends
        .filter(|send| wanted(send))
        .filter_map(|send| Some(format!("{}/{}", send.get("stream")?.as_str()?, send.get("sequence")?.as_u64()?)))
        .collect()
}

/// The account's progress in an answer for which `standing_in` says that it started.
pub fn account_in(answer: &Value) -> Option<AccountProgress> {
    let started_at = moment_in(answer)?.started_at;
    let summary = answer.get("summary");
    let summary = |key: &str| summary.and_then(|summary| summary.get(key));
    Some(AccountProgress {
        figures: Figures {
            level: summary("level").and_then(Value::as_u64),
            chapters: summary("chapters")
                .and_then(|chapters| chapters.get("campaign"))
                .and_then(|campaign| serde_json::from_value(campaign.clone()).ok()),
            achievements: answer.get("achievements").and_then(Value::as_object).map_or(0, Map::len),
            saved_ms: summary("changed_at").and_then(Value::as_u64),
        },
        started_ms: Some(started_at),
        started_on: answer.get("started_on").and_then(Value::as_str).unwrap_or_default().to_owned(),
    })
}

/// What there is to do with the account's progress and the save here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Case {
    /// Not known: nothing is shown, sent or replaced.
    Unknown,
    /// The save here is damaged or incomplete.
    Unreadable,
    /// Neither has anything: the account's progress starts by itself.
    StartEmpty,
    /// The account has nothing and there is a save here: the player may choose it.
    Choose,
    /// The account started with nothing and there is a save here, which can still take its place.
    ChooseOrJoin,
    /// The account has progress and the save here is another one.
    Join,
    /// The save here goes on from the account's, now or at the next start of the game.
    Active,
    /// It did, and the service has less than this computer has seen, as when it was put back from a copy
    /// of its own: a generation that started earlier. The player chooses which to keep.
    WentBack,
}

/// The case of an account whose progress is `standing`, whose save here has the owner `owner` (`None`
/// when the only save here is nobody's, which it may still choose) and holds `read` (`None` when it
/// could not be read, which says nothing about the save itself).
pub fn case_of(standing: Option<Standing>, owner: Owner, read: Option<SaveState>) -> Case {
    let Some(standing) = standing else {
        return Case::Unknown;
    };
    let joined = match owner {
        Owner::Unknown | Owner::Left => return Case::Unknown,
        Owner::Account { confirmed, .. } => confirmed,
        Owner::Nobody => false,
    };
    match read {
        Some(SaveState::Damaged | SaveState::Incomplete) => return Case::Unreadable,
        None => return Case::Unknown,
        // It joined already: there is nothing to ask.
        _ if joined && standing != Standing::NotStarted => return Case::Active,
        Some(SaveState::Empty | SaveState::Progress) => {}
    }
    match (standing, read == Some(SaveState::Empty)) {
        (Standing::NotStarted, true) => Case::StartEmpty,
        (Standing::NotStarted, false) => Case::Choose,
        (Standing::Started { .. }, true) => Case::Active,
        (Standing::Started { empty_start: true }, false) => Case::ChooseOrJoin,
        (Standing::Started { empty_start: false }, false) => Case::Join,
    }
}

/// A random name for a request or a stream, as the service takes them.
fn random_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    SystemRandom::new().fill(&mut bytes).map_err(|_| "no random numbers from the system")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The reset last sent with no answer: the same request goes again for the same generation, so that
/// one that did arrive is not done twice. Once answered it is over (`end`): a request erases only once.
#[derive(Debug, Default)]
pub struct PendingReset(Option<SentReset>);

#[derive(Debug, Clone)]
struct SentReset {
    account: u64,
    generation: u64,
    started_at: u64,
    request: String,
    /// The save here as it was copied before the request first went out.
    copied: Print,
}

impl PendingReset {
    /// The body that resets the generation of `account` that `now` is of, with the save here copied as
    /// `copied`; and, when the same reset went out before, the save as it was copied then.
    pub fn body(&mut self, account: u64, now: Moment, copied: &Print) -> Result<(Value, Option<Print>), String> {
        let Moment { generation, started_at, .. } = now;
        let same = |sent: &SentReset| (sent.account, sent.generation, sent.started_at) == (account, generation, started_at);
        let before = self.0.take().filter(same);
        let first = before.as_ref().map(|sent| sent.copied.clone());
        let sent = match before {
            Some(sent) => sent,
            None => SentReset { account, generation, started_at, request: random_id()?, copied: copied.clone() },
        };
        let body = json!({ "request": sent.request, "generation": generation, "started_at": started_at });
        self.0 = Some(sent);
        Ok((body, first))
    }

    /// The service answered it: the next one is another.
    pub fn end(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOT_STARTED: Option<Standing> = Some(Standing::NotStarted);
    const EMPTY_START: Option<Standing> = Some(Standing::Started { empty_start: true });
    const STARTED: Option<Standing> = Some(Standing::Started { empty_start: false });

    fn line(state: &str) -> String {
        as_printed(&json!({
            "table": 2, "state": state, "files": { "persistent": "good" }, "other_profiles": 0,
            "level": 47, "xp": 450, "chapters": { "campaign": { "done": 21, "total": 31 }, "raams-shadow": { "done": 0, "total": 3 } },
            "values": { "persistent": { "527": 450 }, "profile": { "66": 3 }, "extras": {} },
            "achievements": { "5": 1700000000000u64, "9": 0 }, "changed_at": 1700000000000u64,
        }))
    }

    #[test]
    fn only_a_clear_answer_says_how_the_account_is() {
        assert_eq!(standing_in(&json!({ "state": "none" })), NOT_STARTED);
        for empty_start in [false, true] {
            let answer = json!({ "state": "started", "generation": 1, "started_at": 1000, "revision": 1, "empty_start": empty_start });
            assert_eq!(standing_in(&answer), Some(Standing::Started { empty_start }));
        }
        for answer in [
            Value::Null,
            json!({}),
            json!([]),
            json!("none"),
            json!({ "state": null }),
            json!({ "state": "None" }),
            json!({ "state": "erased" }),
            json!({ "state": "started" }),
            json!({ "state": "started", "generation": 1, "started_at": 1000, "revision": 1 }),
            json!({ "state": "started", "started_at": 1000, "revision": 1, "empty_start": false }),
            json!({ "state": "started", "generation": 1, "revision": 1, "empty_start": false }),
            json!({ "state": "started", "generation": 1, "started_at": null, "revision": 1, "empty_start": false }),
            json!({ "state": "started", "generation": 1, "started_at": "1000", "revision": 1, "empty_start": false }),
            json!({ "state": "started", "generation": 1, "started_at": 1000, "revision": 1, "empty_start": "no" }),
            json!({ "error": "not_found" }),
        ] {
            assert_eq!(standing_in(&answer), None, "{answer}");
        }
    }

    #[test]
    fn reads_the_runtimes_answer_whole_or_not_at_all() {
        let read = read_output(&format!("[log] a line\n{}\n", line("progress"))).unwrap();
        assert_eq!(read.state, SaveState::Progress);
        // Only the last answer counts, whatever the log says before or after it.
        let among = format!("[i] {{\"format\"\n{}\n{}\n{{other}}\n", line("empty"), line("progress"));
        assert_eq!(read_output(&among).unwrap().state, SaveState::Progress);
        assert!(read_output(&format!("{}\n{{\"error\":\"no\"}}\n", line("progress"))).is_err());
        let figures = Figures { level: Some(47), chapters: Some(Chapters { done: 21, total: 31 }), achievements: 2, saved_ms: Some(5) };
        assert_eq!(read.figures(Some(5)), figures);
        let whole = line("progress");
        for bad in [
            String::new(),
            "nothing here".into(),
            "{\"error\":\"read_save is not a folder that can be opened\"}".into(),
            whole[..whole.len() - 5].to_owned(),
            line("good"),
            whole.replace("\"format\":1", "\"format\":2"),
            whole.replace("\"persistent\":{\"527\"", "\"other\":{\"527\""),
            whole.replace("\"table\":2", "\"table\":-2"),
        ] {
            assert!(read_output(&bad).is_err(), "{bad}");
        }
        // Figures it could not work out are left out, not zero.
        let without = whole.replace("\"level\":47", "\"level\":null");
        assert_eq!(read_output(&without).unwrap().figures(None).level, None);
    }

    #[test]
    fn only_a_save_with_progress_is_sent_with_values() {
        // The two names are new each time.
        let named = |mut body: Value| {
            for (key, name) in [("request", "r"), ("stream", "s")] {
                assert!(body[key].as_str().is_some_and(|id| id.len() >= 16), "{body}");
                body[key] = json!(name);
            }
            body
        };
        let start = || read_output(&line("progress")).unwrap().start_body(false, &[]).unwrap().unwrap();
        assert_ne!(start()["request"], start()["request"]);
        let body = named(start());
        let expected = json!({
            "request": "r", "stream": "s", "table": 2, "empty": false,
            "values": { "persistent": { "527": 450 }, "profile": { "66": 3 }, "extras": {} },
            "achievements": { "5": 1700000000000u64, "9": 0 },
        });
        assert_eq!(body, expected);
        for state in ["empty", "progress"] {
            let empty = read_output(&line(state)).unwrap().start_body(true, &[]).unwrap().unwrap();
            assert_eq!(named(empty), json!({ "request": "r", "stream": "s", "table": 2, "empty": true }));
        }
        assert_eq!(read_output(&line("empty")).unwrap().start_body(false, &[]).unwrap(), None);
        // With no values, records that hold something are enough, and an empty start never has any.
        let record = |wave: u64| [json!({ "mode": "horde", "map": "m", "difficulty": "d", "wave": wave, "score": 0 })];
        assert_eq!(read_output(&line("empty")).unwrap().start_body(false, &record(0)).unwrap(), None);
        let body = read_output(&line("empty")).unwrap().start_body(false, &record(1)).unwrap().unwrap();
        assert_eq!((&body["empty"], &body["records"]), (&json!(false), &json!(record(1))));
        assert!(read_output(&line("progress")).unwrap().start_body(true, &record(1)).unwrap().unwrap().get("records").is_none());
        for state in ["incomplete", "damaged"] {
            for empty in [false, true] {
                assert_eq!(read_output(&line(state)).unwrap().start_body(empty, &record(1)).unwrap(), None, "{state}");
            }
        }
    }

    /// `line`, with these states of its files and these keys more.
    fn with_files(state: &str, files: Value, more: Value) -> SaveRead {
        let mut answer: Value = serde_json::from_str(&line(state)).unwrap();
        answer["files"] = files;
        answer.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let text = answer.to_string();
        read_output(&format!("{{\"format\":1,{}", text[1..].replace("\"format\":1,", ""))).unwrap()
    }

    #[test]
    fn says_what_is_wrong_in_a_save_only_when_it_is_known() {
        for (files, trouble, mends) in [
            (json!({ "persistent": "good", "profile": "lost" }), Some(Trouble::Lost), false),
            (json!({ "persistent": "damaged", "profile": "restorable" }), Some(Trouble::Damaged), false),
            (json!({ "persistent": "restorable", "profile": "good" }), None, true),
            (json!({ "persistent": "restorable", "profile": "ambiguous" }), None, false),
            (json!({ "persistent": "something new" }), None, false),
        ] {
            let read = with_files("damaged", files.clone(), json!({}));
            assert_eq!((read.trouble(), read.mends_itself()), (trouble, mends), "{files}");
        }
        assert!(!with_files("progress", json!({ "persistent": "restorable" }), json!({})).mends_itself());
    }

    #[test]
    fn the_runtimes_reading_of_the_owner_has_to_agree() {
        let own = |confirmed| Owner::Account { id: 42, confirmed };
        let owners = [Owner::Nobody, own(false), own(true), Owner::Account { id: 77, confirmed: true }, Owner::Unknown];
        let read = |more: Value| with_files("progress", json!({}), more);
        // A runtime that does not say it yet, also with a word this launcher does not know.
        assert!(owners.iter().all(|owner| read(json!({ "other_name": true })).agrees(*owner)));
        for (account, ownership, agrees) in [
            (Value::Null, "none", Some(Owner::Nobody)),
            (json!(42), "provisional", Some(own(false))),
            (json!(42), "confirmed", Some(own(true))),
            (json!(42), "none", None),
            (Value::Null, "confirmed", None),
            (Value::Null, "unknown", None),
        ] {
            let read = read(json!({ "account": account, "ownership": ownership }));
            for owner in owners {
                assert_eq!(read.agrees(owner), Some(owner) == agrees, "{account} {ownership} {owner:?}");
            }
        }
    }

    #[test]
    fn a_copy_takes_the_seat_or_the_gamertags_folder_and_stays_under_the_limit() {
        let save = crate::test_support::TempFolder::new("copy-files");
        assert_eq!(copy_of(&save, "Anya Test").unwrap(), None);
        crate::test_support::example_save(&save, "old", false);
        let names = |gamertag: &str| -> Vec<String> {
            copy_of(&save, gamertag).unwrap().unwrap().as_object().unwrap().keys().cloned().collect()
        };
        let common = ["PlayerStorage.dat", "achievements/4D5308AB-raams-shadow.txt", "achievements/4D5308AB.toml"];
        // An empty file is sent as such.
        assert_eq!(names("Anya Test"), [&common[..], &["profile/63E83FFE", "profile/63E83FFF"]].concat());
        assert_eq!(names("Baird"), common);
        let copy = copy_of(&save, "Anya Test").unwrap().unwrap();
        assert_eq!((&copy["PlayerStorage.dat"], &copy["profile/63E83FFE"]), (&json!(BASE64.encode("old level")), &json!("")));
        std::fs::write(save.join("achievements/4D5308AB.toml"), vec![b'#'; COPY_MAX_BYTES]).unwrap();
        assert_eq!(copy_of(&save, "Anya Test").unwrap(), None);
    }

    #[test]
    fn reads_the_moment_and_what_was_taken_off() {
        let now = Moment { started_at: 1_700_000_000_123, revision: 57, generation: 3 };
        assert_eq!(moment_in(&json!({ "generation": 3, "started_at": 1_700_000_000_123u64, "revision": 57 })), Some(now));
        assert_eq!(moment_in(&json!({ "state": "none" })), None);
        assert_eq!(moment_in(&json!({ "generation": 3, "started_at": 1000 })), None);
        assert_eq!(moment_in(&json!({ "generation": 3, "revision": 57 })), None);
        let answer = json!({ "undone": [
            { "stream": "a", "sequence": 1, "undone": true }, { "stream": "a", "sequence": 2, "undone": false },
            { "stream": "a", "undone": true }, { "stream": "a", "sequence": 3 }, 7,
        ] });
        assert_eq!((undone_in(&answer, true), undone_in(&answer, false)), (vec!["a/1".to_owned()], vec!["a/2".to_owned()]));
        assert!(undone_in(&json!({}), true).is_empty());
    }

    #[test]
    fn tells_what_the_system_took_off_from_what_the_team_did() {
        let answer = json!({ "undone": [
            { "stream": "a", "sequence": 0, "undone": true, "by": "system" }, { "stream": "a", "sequence": 1, "undone": true },
            { "stream": "a", "sequence": 2, "undone": true, "by": "somebody" }, { "stream": "a", "sequence": 3, "undone": true, "by": 7 },
            { "stream": "a", "sequence": 4, "undone": false, "by": "system" }, { "stream": "a", "undone": true, "by": "system" },
        ] });
        assert_eq!(undone_by_system(&answer), ["a/0"]);
        assert_eq!(undone_in(&answer, true), ["a/0", "a/1", "a/2", "a/3"]);
        assert_eq!(undone_in(&answer, false), ["a/4"]);
        assert!(undone_by_system(&json!({})).is_empty() && undone_by_system(&json!({ "undone": "soon" })).is_empty());
    }

    #[test]
    fn reads_the_sends_with_values_left_out_and_passes_over_what_it_does_not_understand() {
        let answer = json!({
            "undone": [{ "stream": "a", "sequence": 9, "undone": true }],
            "left_out": [
                { "stream": "a", "sequence": 0, "left_out": true }, { "stream": "a", "sequence": 1, "left_out": false },
                { "stream": "a", "sequence": 2, "left_out": true, "since": 5, "values": ["x"] },
                { "stream": "a", "left_out": true }, { "sequence": 3, "left_out": true }, { "stream": "a", "sequence": 4 },
                { "stream": 7, "sequence": 5, "left_out": true }, { "stream": "a", "sequence": -6, "left_out": true },
                { "stream": "a", "sequence": "7", "left_out": true }, { "stream": "a", "sequence": 8, "left_out": "yes" }, 7, null, [],
            ],
        });
        assert_eq!((left_out_in(&answer, true), left_out_in(&answer, false)), (vec!["a/0".to_owned(), "a/2".to_owned()], vec!["a/1".to_owned()]));
        assert_eq!(undone_in(&answer, true), ["a/9"]);
        assert!(lists_left_out(&answer) && lists_left_out(&json!({ "left_out": [] })));
        for answer in [json!({}), json!({ "left_out": "soon" }), json!({ "left_out": null }), json!({ "left_out": { "stream": "a" } })] {
            assert!(left_out_in(&answer, true).is_empty() && left_out_in(&answer, false).is_empty() && !lists_left_out(&answer), "{answer}");
        }
    }

    #[test]
    fn what_there_is_to_do_in_every_case() {
        let (own, joined) = (Owner::Account { id: 1, confirmed: false }, Owner::Account { id: 1, confirmed: true });
        let (empty, progress) = (Some(SaveState::Empty), Some(SaveState::Progress));
        for (standing, owner, read, case) in [
            (NOT_STARTED, own, empty, Case::StartEmpty),
            (NOT_STARTED, own, progress, Case::Choose),
            // The service lost it, or it was never there: it is asked again, never assumed.
            (NOT_STARTED, joined, progress, Case::Choose),
            (EMPTY_START, own, empty, Case::Active),
            (EMPTY_START, own, progress, Case::ChooseOrJoin),
            (EMPTY_START, Owner::Nobody, progress, Case::ChooseOrJoin),
            (EMPTY_START, joined, progress, Case::Active),
            (STARTED, own, empty, Case::Active),
            (STARTED, own, progress, Case::Join),
            (STARTED, joined, progress, Case::Active),
        ] {
            assert_eq!(case_of(standing, owner, read), case, "{standing:?} {owner:?} {read:?}");
        }
    }

    #[test]
    fn with_no_answer_or_a_save_not_read_there_is_nothing_to_do() {
        let own = Owner::Account { id: 1, confirmed: false };
        let joined = Owner::Account { id: 1, confirmed: true };
        let states = [None, Some(SaveState::Empty), Some(SaveState::Progress), Some(SaveState::Incomplete), Some(SaveState::Damaged)];
        for owner in [own, joined, Owner::Nobody, Owner::Unknown] {
            for read in states {
                assert_eq!(case_of(None, owner, read), Case::Unknown);
            }
            for standing in [NOT_STARTED, EMPTY_START, STARTED] {
                for read in states {
                    let case = case_of(standing, owner, read);
                    if owner == Owner::Unknown {
                        assert_eq!(case, Case::Unknown);
                    } else if matches!(read, Some(SaveState::Incomplete | SaveState::Damaged)) {
                        assert_eq!(case, Case::Unreadable);
                    } else if read.is_none() {
                        assert_eq!(case, Case::Unknown);
                    }
                }
            }
        }
    }

    #[test]
    fn shows_the_accounts_progress_with_what_the_service_worked_out() {
        let answer = json!({
            "state": "started", "generation": 3, "revision": 57, "table": 2, "started_at": 1000, "started_on": "Windows", "empty_start": false,
            "values": { "persistent": {}, "profile": {}, "extras": {} },
            "summary": { "level": 62, "chapters": { "campaign": { "done": 31, "total": 31 } }, "changed_at": 2000 },
            "achievements": { "1": 5, "2": 6 },
        });
        let account = account_in(&answer).unwrap();
        assert_eq!((account.started_ms, account.started_on.as_str()), (Some(1000), "Windows"));
        let figures = Figures { level: Some(62), chapters: Some(Chapters { done: 31, total: 31 }), achievements: 2, saved_ms: Some(2000) };
        assert_eq!(account.figures, figures);
        assert_eq!(account_in(&json!({ "state": "none" })), None);
    }

    #[test]
    fn a_reset_with_no_answer_goes_again_as_the_same_one() {
        let mut pending = PendingReset::default();
        let at = |generation, started_at, revision| Moment { started_at, revision, generation };
        let copied = |size| vec![("a file".to_owned(), size, None)];
        let (first, before) = pending.body(1, at(4, 1000, 1), &copied(1)).unwrap();
        assert_eq!(before, None);
        assert_eq!((&first["generation"], &first["started_at"]), (&json!(4), &json!(1000)));
        // What was earned meanwhile does not make it another one.
        assert_eq!(pending.body(1, at(4, 1000, 2), &copied(2)).unwrap(), (first.clone(), Some(copied(1))));
        assert_eq!(pending.body(1, at(4, 1000, 2), &copied(3)).unwrap(), (first.clone(), Some(copied(1))));
        // Once answered, the next one is another.
        pending.end();
        let mut last = pending.body(1, at(4, 1000, 2), &copied(3)).unwrap();
        assert_eq!(last.1, None);
        assert_ne!(last.0["request"], first["request"]);
        // Another generation, also with the same number, or another account does.
        for (account, now) in [(1, at(5, 1000, 1)), (1, at(5, 2000, 1)), (2, at(5, 2000, 1))] {
            let next = pending.body(account, now, &copied(3)).unwrap();
            assert_eq!(next.1, None);
            assert_ne!(next.0["request"], last.0["request"]);
            last = next;
        }
    }

    #[cfg(unix)]
    #[test]
    fn runs_the_runtime_and_takes_no_answer_for_an_empty_save() {
        use std::os::unix::fs::PermissionsExt;
        let runtime = crate::test_support::TempFolder::new("read-save");
        let program = crate::runtime::executable_path(&runtime);
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        let stand_in = |script: &str| {
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            read_save(&runtime, Path::new("/Saves/players/2"))
        };
        let answer = line("progress");
        let script = format!("[ \"$1\" = '--read_save=/Saves/players/2' ] && [ \"$#\" = 1 ] && echo '{answer}'");
        assert_eq!(stand_in(&script).unwrap().state, SaveState::Progress);
        assert!(stand_in("exit 0").is_err());
        assert!(stand_in("echo '{\"error\":\"no\"}'; exit 1").is_err());
        assert!(stand_in(&format!("echo '{answer}'; exit 1")).is_err());
        std::fs::remove_file(&program).unwrap();
        assert!(read_save(&runtime, Path::new("/Saves")).is_err());
    }

    #[test]
    fn the_start_of_the_game_waits_for_a_good_answer_and_no_longer_than_its_limit() {
        use tauri::async_runtime::block_on;
        let good = json!({ "state": "started", "started_at": 1000, "revision": 5, "generation": 1, "empty_start": false, "values": {} });
        let ask = |limit: u64, after: u64, result: Result<Value, AlboriaError>| {
            let asked = Instant::now();
            let request = async {
                tokio::time::sleep(Duration::from_millis(after)).await;
                result
            };
            (block_on(answer_for_play(Duration::from_millis(limit), request)), asked.elapsed())
        };
        assert_eq!(ask(5000, 0, Ok(good.clone())).0, Some(Said::Answer(good.clone())));
        // Whatever the service says of the progress is the game's to read.
        assert_eq!(ask(5000, 0, Ok(json!({ "state": "none" }))).0, Some(Said::Answer(json!({ "state": "none" }))));
        // An answer that comes too late is not waited for.
        let (answer, waited) = ask(100, 20_000, Ok(good.clone()));
        assert!(answer.is_none() && waited >= Duration::from_millis(100) && waited < Duration::from_secs(10), "{waited:?}");
        // One that is not an answer is none.
        for other in [Value::Null, json!("text"), json!([good])] {
            assert_eq!(ask(5000, 0, Ok(other.clone())).0, None, "{other}");
        }
        let refused = |status: u16, error: &str| ask(20_000, 0, Err(AlboriaError { status, ..AlboriaError::local_error(error, "") }));
        assert_eq!(refused(404, "not_found").0, Some(Said::NotFound));
        for (status, error) in [(0, "network"), (0, "progressChanged"), (400, "bad_request"), (401, "not_signed_in"), (403, "banned"), (429, "slow_down"), (500, "server"), (503, "server")] {
            let (answer, waited) = refused(status, error);
            assert!(answer.is_none() && waited < Duration::from_secs(10), "{status} {error}");
        }
        assert_eq!(PLAY_WAIT, Duration::from_secs(3));
    }

    #[test]
    fn the_name_of_the_stream_goes_encoded_in_the_address() {
        assert_eq!(state_route(None), "/v1/azura/progress");
        assert_eq!(state_route(Some("aB3_-x")), "/v1/azura/progress?stream=aB3_-x");
        assert_eq!(state_route(Some("a b&c=d#e/f?g%+ñ")), "/v1/azura/progress?stream=a%20b%26c%3Dd%23e%2Ff%3Fg%25%2B%C3%B1");
    }
}
