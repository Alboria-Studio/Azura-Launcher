//! What the launcher does between the save of this computer and the progress of the account that
//! plays: it looks at both, starts the account's progress from the save, takes the account's in its
//! place, or erases both.
//!
//! Every step runs with the game closed, begins with the answer of the service it was given and works
//! out the case again (`progress::case_of`): what the player saw may have changed since. The order is
//! always a whole copy of the save, then the service, then the save here. Whatever fails, the save
//! stays as it was and is asked about again.
//!
//! The saves are not held during a request (`saves::Held::aside`): a game may have started meanwhile, or
//! another save been put here. So whatever goes on after an answer looks again at the save it was about.

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::alboria::AlboriaError;
use crate::progress::{self, AccountProgress, Case, Figures, PendingReset, SaveRead, SaveState, Trouble};
use crate::save_accounts::{self, Active, Moment, Owner, Record, Standing, Start};
use crate::save_backups::{BackupKind, Place, Store};
use crate::save_files::{self, Scope};
use crate::saves::{self, SavesError};
use crate::sends_left;
use crate::settings::SettingsPaths;
use crate::wave_records;

impl From<SavesError> for AlboriaError {
    fn from(error: SavesError) -> Self {
        let kind = match error {
            SavesError::GameRunning(_) => "gameRunning",
            SavesError::BackupFailed(_) => "backupFailed",
            _ => "saves",
        };
        AlboriaError::local_error(kind, format!("{error:?}"))
    }
}

impl From<std::io::Error> for AlboriaError {
    fn from(error: std::io::Error) -> Self {
        let kind = if save_files::is_in_use(&error) { "gameRunning" } else { "saves" };
        AlboriaError::local_error(kind, error.to_string())
    }
}

/// Whether what was earned here is in the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Sending {
    Saved,
    Waiting,
}

/// A save here that the account does not use: nobody owns it, and it holds progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OtherSave {
    #[serde(flatten)]
    pub figures: Figures,
    /// The player was told of it, playing with this account's save.
    pub told: bool,
}

/// How the account's progress and the save here are, for the interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub case: Case,
    pub account: Option<AccountProgress>,
    pub here: Option<Figures>,
    /// Only for `Case::Active`, and when it is certain.
    pub sending: Option<Sending>,
    /// Only for `Case::Unreadable`.
    pub trouble: Option<Trouble>,
    /// The account's progress started now by itself, from nothing.
    pub started_empty: bool,
    /// The player has not been told yet what is sent, so nothing is.
    pub needs_telling: bool,
    /// The team took something off the account's progress and the player has not been told.
    pub corrected: bool,
    /// The service does not count something that cannot be earned by playing, a whole send or some of its
    /// values, and the player has not been told.
    pub not_counted: bool,
    /// The sends that `corrected` and `not_counted` are about, for `saw_correction`: by their name those taken
    /// off, and after `LEFT_OUT` those that count without some of their values.
    pub taken_off: Vec<String>,
    /// The save here can be left for another account.
    pub can_leave: bool,
    /// Only for `Case::Active`, once the player was told what is sent.
    pub other: Option<OtherSave>,
    /// What `account` says, for which save is played.
    #[serde(skip)]
    pub standing: Standing,
}

/// The save of `account` on this computer and what is needed to work on it.
pub struct AccountSave<'a> {
    /// The saves folder.
    pub root: &'a Path,
    pub account: u64,
    pub gamertag: &'a str,
    /// The player was told on this computer what is sent of their progress. Until then nothing is.
    pub told: bool,
    /// The build that writes the progress (`save_accounts::game_version`), in every body that is sent.
    pub game: &'a str,
    pub backups: &'a Store,
    /// Reads a save (`progress::read_save`).
    pub read: &'a dyn Fn(&Path) -> Result<SaveRead, String>,
    /// Sends a body to a route of the service as `account`, and gives its answer. The saves are free
    /// meanwhile: when they cannot be held again (`lost_hold`), nothing here may be touched after it.
    pub send: &'a dyn Fn(&str, &Value) -> Result<Value, AlboriaError>,
}

/// The save here as it is now.
struct Here {
    active: Active,
    read: Option<SaveRead>,
    case: Case,
}

fn unclear() -> AlboriaError {
    AlboriaError::local_error("progress", "the service's answer does not say how the progress is")
}

/// The save or the account changed since the player was asked.
fn changed() -> AlboriaError {
    AlboriaError::local_error("progressChanged", "the account's progress or the save is not as it was shown")
}

fn local(error: String) -> AlboriaError {
    AlboriaError::local_error("saves", error)
}

/// Whether what the save `folder`, which holds `read`, earned is in the account, whose progress is `answer`.
/// Once the account does not count some send, or some of its values, what the save has beyond it may be that
/// and not something to send: then the sends kept in the save say which, and `None` is when they do not.
fn sending_of(folder: &Path, read: &SaveRead, answer: &Value) -> Option<Sending> {
    let waits = if !progress::has_more(read, answer) {
        false
    } else if progress::undone_in(answer, true).is_empty() && progress::left_out_in(answer, true).is_empty() {
        true
    } else {
        sends_left::something_waits(folder, read, answer)?
    };
    Some(if waits { Sending::Waiting } else { Sending::Saved })
}

/// What goes before the name of a send in `Look::taken_off` when only some of its values are left out: if the
/// team takes the whole send off while the window is open, that is still to be told.
const LEFT_OUT: &str = "left_out:";

/// Brings the sends that the player was told of in `record` up to `answer`. Each is told once, whether the
/// service leaves out the whole send or some of its values, so one told for a reason is known for the other.
/// Only what the team takes off is told apart. One given back is forgotten: left out again, it is news.
fn update_told(record: &mut Record, answer: &Value) {
    let Record { undone_told, left_out_told, .. } = record;
    let known = |sends: Vec<String>, told: &[String], other: &[String]| -> Vec<String> {
        sends.into_iter().filter(|send| other.contains(send) && !told.contains(send)).collect()
    };
    let undone = known(progress::undone_by_system(answer), undone_told, left_out_told);
    let left_out = known(progress::left_out_in(answer, true), left_out_told, undone_told);
    undone_told.extend(undone);
    left_out_told.extend(left_out);
    for (told, again) in [(undone_told, progress::undone_in(answer, false)), (left_out_told, progress::left_out_in(answer, false))] {
        told.retain(|send| !again.contains(send));
    }
}

/// Whether `error` says that the service has not taken a start and never will. Any other failure says
/// nothing of it: no connection, a session that ran out, a service that is off or does not know the
/// table yet.
fn refuses_start(error: &AlboriaError) -> bool {
    matches!((error.status, error.error.as_str()), (400 | 413, _) | (409, "already_started" | "stream_used"))
}

/// The same of a whole copy: the generation it is of is over, or the copy is not right.
fn refuses_copy(error: &AlboriaError) -> bool {
    matches!((error.status, error.error.as_str()), (400 | 413, _) | (409, "progress_reset" | "not_started"))
}

/// Whether `error` says that the service takes no progress from a development build. It wrote nothing, and
/// it is not asked again by itself for the same build.
fn refuses_build(error: &AlboriaError) -> bool {
    error.status == 403 && error.error == "dev_build"
}

/// Does `step` for `account`, told whether the player knows what is sent of their progress. When the step
/// is the player closing that notice (`telling`), they count as told from then on only if it ends well:
/// after a failure the notice comes back, and until then nothing more is sent.
pub fn with_told<T>(paths: &SettingsPaths, account: u64, telling: bool, step: impl FnOnce(bool) -> Result<T, AlboriaError>) -> Result<T, AlboriaError> {
    let told = telling || paths.progress_told(account).map_err(local)?;
    let done = step(told)?;
    if telling {
        paths.set_progress_told(account).map_err(local)?;
    }
    Ok(done)
}

/// Whether `error` says that the saves could not be held again after a request.
fn lost_hold(error: &AlboriaError) -> bool {
    matches!(error.error.as_str(), "gameRunning" | "saves")
}

/// The save goes with the account's progress.
fn is_confirmed(active: &Active) -> bool {
    matches!(active.owner, Owner::Account { confirmed: true, .. })
}

impl AccountSave<'_> {
    /// The save here, and what there is to do by the service's `answer`.
    fn here(&self, answer: &Value) -> Result<Here, AlboriaError> {
        let standing = progress::standing_in(answer).ok_or_else(unclear)?;
        let active = save_accounts::active(self.root, Some(self.account), Some(standing))?;
        // The runtime reads only a folder that exists, and a new save says whose it is.
        save_accounts::ensure(&active)?;
        let active = save_accounts::active(self.root, Some(self.account), Some(standing))?;
        let read = (self.read)(&active.folder).map_err(|error| log::warn!("The save was not read: {error}")).ok();
        let read = read.filter(|read| {
            let agrees = read.agrees(active.owner);
            if !agrees {
                log::warn!("The runtime does not find the save to be of who the launcher does");
            }
            agrees
        });
        let mut case = progress::case_of(Some(standing), active.owner, read.as_ref().map(|read| read.state));
        if case == Case::Unreadable && read.as_ref().is_some_and(SaveRead::mends_itself) {
            case = Case::Unknown;
        }
        if is_confirmed(&active) {
            case = after_a_copy(case, &save_accounts::record_of(&active.folder), read.as_ref(), answer);
        }
        Ok(Here { active, read, case })
    }

    /// The save `active` as the account's, for its backups.
    fn place(&self, active: &Active) -> Place {
        Place { folder: active.folder.clone(), owner: Some(self.account) }
    }

    /// Gives the save here to the account when nobody owns it: the player chose about it.
    fn take(&self, active: &Active) -> Result<(), AlboriaError> {
        if active.owner == Owner::Nobody {
            save_accounts::mark(&active.folder, self.account, false)?;
        }
        Ok(())
    }

    /// Starts the account's progress from the save `active`, which holds `read`: from its values, or
    /// from nothing when `empty`; in the place of the account's when that is of the moment `replaces`. A
    /// start of the same kind that has no answer yet goes again instead, when the save still holds what it
    /// was read from and no build was refused with it. Returns the account's progress once it is this save's.
    fn start(&self, active: &Active, read: &SaveRead, empty: bool, replaces: Option<Moment>) -> Result<Value, AlboriaError> {
        self.check_told()?;
        let known = save_accounts::start_of(&active.folder, self.account)?.filter(|_| save_accounts::has_base(&active.folder));
        let same = |start: &Start| start.body.is_some() && start.refused.is_none() && start.is_empty() == empty && start.replaces == replaces;
        let start = match known.filter(same) {
            Some(start) => start,
            None => {
                let records = self.records(&active.folder, replaces.is_some())?;
                let mut body = read.start_body(empty, &records).map_err(local)?.ok_or_else(changed)?;
                body["game"] = self.game.into();
                if let Some(Moment { generation, revision, .. }) = replaces {
                    body["restored"] = Value::Bool(true);
                    body["replaces"] = serde_json::json!({ "generation": generation, "revision": revision });
                }
                let copy = if empty { None } else { progress::copy_of(&active.folder, self.gamertag)? };
                let start = Start::new(self.account, body, replaces, copy);
                save_accounts::write_start(&active.folder, &start)?;
                start
            }
        };
        self.send_start(&active.folder, start)
    }

    /// The records of Horde and Beast for a start from the save `folder`: those made with no account, or while
    /// an earlier start had no answer. One that `replaces` the account's progress, which begins with nothing of
    /// it, also has those of the progress that the save goes with.
    fn records(&self, folder: &Path, replaces: bool) -> Result<Vec<Value>, AlboriaError> {
        let mut own = save_accounts::unanswered_streams(folder, self.account)?;
        if replaces {
            own.extend(save_accounts::record_of(folder).started_at.map(|started_at| started_at.to_string()));
        }
        Ok(wave_records::for_start(folder, &own))
    }

    fn check_told(&self) -> Result<(), AlboriaError> {
        if self.told { Ok(()) } else { Err(AlboriaError::local_error("progressNotTold", "the player was not told what is sent")) }
    }

    /// Sends `start` as it was written in the save `folder`, where it stays until it is answered, and
    /// then its whole copy.
    fn send_start(&self, folder: &Path, start: Start) -> Result<Value, AlboriaError> {
        self.check_told()?;
        let body = start.body.as_ref().ok_or_else(changed)?;
        let based = save_accounts::has_base(folder);
        let sent = (self.send)(progress::START_ROUTE, body);
        // Another save put here meanwhile is not the one that was sent.
        let same = || Ok::<_, AlboriaError>(self.has_start(folder, &start)? && save_accounts::has_base(folder) == based);
        let answer = match sent {
            Ok(answer) => answer,
            // The service has a start with this name, and nobody else can have made it.
            Err(AlboriaError { error, progress: Some(answer), .. }) if error == "request_reused" => *answer,
            Err(error) => {
                if (refuses_start(&error) || refuses_build(&error)) && same()? {
                    if refuses_build(&error) && based {
                        let game = body["game"].as_str().unwrap_or_default().to_owned();
                        save_accounts::write_start(folder, &start.clone().refused_for(game))?;
                    } else {
                        save_accounts::drop_start(folder, self.account)?;
                    }
                }
                return Err(error);
            }
        };
        let now = progress::moment_in(&answer).filter(|_| matches!(progress::standing_in(&answer), Some(Standing::Started { .. })));
        let now = now.ok_or_else(unclear)?;
        if !same()? {
            return Err(changed());
        }
        save_accounts::confirm(folder, self.account, now)?;
        if start.copy.is_some() {
            let answered = start.answered(now);
            save_accounts::write_start(folder, &answered)?;
            self.send_copy(folder, &answered)?;
        } else {
            save_accounts::end_start(folder)?;
        }
        Ok(answer)
    }

    /// Whether `start` is still the one of the save `folder` that is not over.
    fn has_start(&self, folder: &Path, start: &Start) -> Result<bool, AlboriaError> {
        Ok(save_accounts::start_of(folder, self.account)?.is_some_and(|now| now == *start))
    }

    /// Sends the first whole copy of an answered start. The progress is in the account already, so a
    /// request that fails stops nothing: the copy goes again another time. An error only when the saves
    /// could not be held again.
    fn send_copy(&self, folder: &Path, start: &Start) -> Result<(), AlboriaError> {
        let body = serde_json::json!({ "generation": start.generation, "started_at": start.started_at, "files": start.copy, "game": self.game });
        let over = match (self.send)(progress::COPY_ROUTE, &body) {
            Ok(_) => true,
            Err(error) if lost_hold(&error) => return Err(error),
            Err(error) if refuses_build(&error) => {
                log::info!("Alboria takes no copy from the development build {}", self.game);
                if self.has_start(folder, start)? {
                    save_accounts::write_start(folder, &start.clone().refused_for(self.game.to_owned()))?;
                }
                false
            }
            Err(error) => {
                log::warn!("The first whole copy of the save was not taken: {} {}", error.status, error.error);
                refuses_copy(&error)
            }
        };
        if over
            && self.has_start(folder, start)?
            && let Err(error) = save_accounts::end_start(folder)
        {
            log::warn!("The copy that was sent could not be removed: {error}");
        }
        Ok(())
    }

    /// Whether some save here does not say whose it is: it could be this account's.
    fn some_unknown(&self) -> Result<bool, AlboriaError> {
        Ok(some_unknown(self.root)?)
    }

    /// How things are, by the service's `answer`. What needs no question is done: the save nobody owns
    /// goes to the account that may have it, an account and a save with nothing start together, and an
    /// empty save goes on from the account's progress. Until the player was told, nothing is sent and
    /// no save goes with the account.
    pub fn look(&self, answer: &Value) -> Result<Look, AlboriaError> {
        self.look_with(answer, true)
    }

    /// Goes on with a start of the save `folder` that is not over: what is left of it is sent again as
    /// it was. Returns the account's progress when something was sent: the save has to be looked at again.
    fn go_on(&self, folder: &Path, answer: &Value, read: Option<&SaveRead>) -> Result<Option<Value>, AlboriaError> {
        let Some(start) = save_accounts::start_of(folder, self.account)?.filter(|_| self.told) else {
            return Ok(None);
        };
        if let Some(build) = &start.refused {
            if build == self.game {
                return Ok(None);
            }
            // The service never took it, and it names the build that was refused: a new one is made for
            // this build, by the same rules as the first.
            if start.body.is_some() {
                save_accounts::drop_start(folder, self.account)?;
                return Ok(None);
            }
        }
        if start.body.is_none() {
            self.send_copy(folder, &start)?;
            return Ok(Some(answer.clone()));
        }
        let holds_progress = read.is_some_and(|read| read.state == SaveState::Progress);
        let replaced = !save_accounts::has_base(folder);
        match progress::standing_in(answer).ok_or_else(unclear)? {
            // It never arrived, and the save is another one since: the player is asked about that one.
            Standing::NotStarted if (start.is_empty() && holds_progress) || replaced => {
                save_accounts::drop_start(folder, self.account)?;
                return Ok(None);
            }
            // The same: this start would have ended the empty one, or the older progress it replaces.
            Standing::Started { empty_start } if replaced && not_there_yet(&start, empty_start, answer) => {
                save_accounts::drop_start(folder, self.account)?;
                return Ok(None);
            }
            // It never arrived, and another computer started from nothing: the player has not seen that
            // this save would take its place.
            Standing::Started { empty_start: true } if !start.is_empty() => {
                // A save with records alone asks nothing: it goes on from the account's progress.
                if read.is_some_and(|read| read.state == SaveState::Empty) {
                    save_accounts::drop_start(folder, self.account)?;
                }
                return Ok(None);
            }
            _ => {}
        }
        match self.send_start(folder, start) {
            Ok(answer) => Ok(Some(answer)),
            Err(AlboriaError { error, progress: Some(answer), .. }) if error == "already_started" => Ok(Some(*answer)),
            Err(error) if refuses_build(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Whether the start kept in the save `folder` was refused for being of this same development build.
    fn is_refused(&self, folder: &Path) -> Result<bool, AlboriaError> {
        Ok(save_accounts::start_of(folder, self.account)?.is_some_and(|start| start.refused.as_deref() == Some(self.game)))
    }

    fn look_with(&self, answer: &Value, may_start: bool) -> Result<Look, AlboriaError> {
        let standing = progress::standing_in(answer).ok_or_else(unclear)?;
        save_accounts::settle(self.root, self.account, standing)?;
        let Here { active, read, mut case } = self.here(answer)?;
        if may_start && let Some(answer) = self.go_on(&active.folder, answer, read.as_ref())? {
            return self.look_with(&answer, false);
        }

        if case == Case::StartEmpty {
            if !may_start || !self.told || self.some_unknown()? || self.is_refused(&active.folder)? {
                case = Case::Unknown;
            } else if let Some(read) = &read {
                // Records of Horde and Beast are progress, though the save has no other.
                let empty = !wave_records::hold_something(&self.records(&active.folder, false)?);
                return match self.start(&active, read, empty, None) {
                    Ok(answer) => Ok(Look { started_empty: true, ..self.look_with(&answer, false)? }),
                    Err(AlboriaError { error, progress: Some(answer), .. }) if error == "already_started" => self.look_with(&answer, false),
                    Err(error) if refuses_build(&error) => self.look_with(answer, false),
                    Err(error) => Err(error),
                };
            }
        }
        let (mut corrected, mut not_counted, mut taken_off) = (false, false, Vec::new());
        if case == Case::Active && let Some(now) = progress::moment_in(answer) {
            if !is_confirmed(&active) {
                // An empty save that goes on from the account's progress. Opened once without an
                // account, it has files and is still nobody's.
                if self.told {
                    self.take(&active)?;
                    save_accounts::confirm(&active.folder, self.account, now)?;
                }
            } else {
                let empty = read.as_ref().is_some_and(|read| read.state == SaveState::Empty);
                (corrected, not_counted, taken_off) = self.follow(&active.folder, answer, now, empty)?;
            }
        }
        let sending = read.as_ref().filter(|_| case == Case::Active);
        let account = progress::account_in(answer);
        let shows_other = case == Case::Active && self.told && account.is_some();
        Ok(Look {
            case,
            other: if shows_other { self.other(&active.folder)? } else { None },
            account,
            here: read.as_ref().map(|read| read.figures(saves::last_saved(&active.folder))),
            sending: sending.and_then(|read| sending_of(&active.folder, read, answer)),
            trouble: read.as_ref().filter(|_| case == Case::Unreadable).and_then(SaveRead::trouble),
            started_empty: false,
            needs_telling: !self.told,
            corrected,
            not_counted,
            taken_off,
            can_leave: case == Case::Choose && save_accounts::can_hand_over(self.root, self.account)?,
            standing,
        })
    }

    /// The save here that nobody owns, when it holds progress, beside the account's in `folder`.
    fn other(&self, folder: &Path) -> Result<Option<OtherSave>, AlboriaError> {
        let Some(other) = save_accounts::nobodys(self.root)?.filter(|other| other.folder != folder) else {
            return Ok(None);
        };
        let read = (self.read)(&other.folder).map_err(|error| log::warn!("The save that nobody owns was not read: {error}")).ok();
        let read = read.filter(|read| read.agrees(other.owner) && read.state == SaveState::Progress);
        let told = save_accounts::record_of(folder).other_told;
        Ok(read.map(|read| OtherSave { figures: read.figures(saves::last_saved(&other.folder)), told }))
    }

    /// Notes in the save `folder` how far the account's progress is, and says whether something was taken
    /// off it that the player was not told of: by the team, by the service itself (a send or some of its
    /// values), and which sends, as in `Look::taken_off`. An `empty` save goes on from the account's progress
    /// however old that is.
    fn follow(&self, folder: &Path, answer: &Value, now: Moment, empty: bool) -> Result<(bool, bool, Vec<String>), AlboriaError> {
        let mut record = save_accounts::record_of(folder);
        if empty || record.seen.is_none_or(|seen| seen <= now) {
            record.seen = Some(now);
        }
        // Going on from an earlier generation than its own, it goes with that one from now on.
        if empty && record.started_at.is_some_and(|own| now.started_at < own) {
            record.generation = Some(now.generation);
            record.started_at = Some(now.started_at);
        }
        update_told(&mut record, answer);
        save_accounts::write_record(folder, self.account, &record)?;
        let by_system = progress::undone_by_system(answer);
        let undone = progress::undone_in(answer, true);
        // Of a send that is taken off whole, that is what is said.
        let mut left_out = progress::left_out_in(answer, true);
        left_out.retain(|send| !record.left_out_told.contains(send) && !undone.contains(send));
        let mut news = undone;
        news.retain(|send| !record.undone_told.contains(send));
        let (system, team) = (news.iter().any(|send| by_system.contains(send)), news.iter().any(|send| !by_system.contains(send)));
        let not_counted = system || !left_out.is_empty();
        news.extend(left_out.iter().map(|send| format!("{LEFT_OUT}{send}")));
        Ok((team, not_counted, news))
    }

    /// The player was told of the sends `shown` (`Look::taken_off`), taken off the account's progress by the
    /// team or by the service, whole or some of their values. Any other in `answer` came after that look, and is
    /// still to be told.
    pub fn saw_correction(&self, answer: &Value, shown: &[String]) -> Result<Look, AlboriaError> {
        let here = self.here(answer)?;
        if is_confirmed(&here.active) {
            let mut record = save_accounts::record_of(&here.active.folder);
            for send in shown {
                let (told, send) = match send.strip_prefix(LEFT_OUT) {
                    Some(send) => (&mut record.left_out_told, send),
                    None => (&mut record.undone_told, send.as_str()),
                };
                if !told.iter().any(|known| known == send) {
                    told.push(send.to_owned());
                }
            }
            update_told(&mut record, answer);
            // Only those of this generation: the others are never listed again.
            let undone = progress::undone_in(answer, true);
            record.undone_told.retain(|send| undone.contains(send));
            // A service that does not list those with values left out says nothing of them.
            if progress::lists_left_out(answer) {
                let left_out = progress::left_out_in(answer, true);
                record.left_out_told.retain(|send| left_out.contains(send));
            }
            save_accounts::write_record(&here.active.folder, self.account, &record)?;
        }
        self.look_with(answer, false)
    }

    /// The player was told of the save here that the account does not use.
    pub fn saw_other(&self, answer: &Value) -> Result<Look, AlboriaError> {
        let here = self.here(answer)?;
        if is_confirmed(&here.active) {
            save_accounts::tell_other(&here.active.folder, self.account)?;
        }
        self.look_with(answer, false)
    }

    /// The player chose the save here for the account. When another computer chose first meanwhile, the
    /// save stays as it is and what the account has now is shown.
    pub fn choose(&self, answer: &Value) -> Result<Look, AlboriaError> {
        self.check_told()?;
        let here = self.here(answer)?;
        if !matches!(here.case, Case::Choose | Case::ChooseOrJoin) {
            return Err(changed());
        }
        self.start_from(&here, None)
    }

    /// Starts the account's progress from the save here, after a backup of it, in the place of the
    /// account's when that is of the moment `replaces`.
    fn start_from(&self, here: &Here, replaces: Option<Moment>) -> Result<Look, AlboriaError> {
        let read = here.read.as_ref().ok_or_else(changed)?;
        self.take(&here.active)?;
        self.backups.create(&self.place(&here.active), BackupKind::BeforeAccount)?;
        match self.start(&here.active, read, false, replaces) {
            Ok(answer) => self.look_with(&answer, false),
            Err(AlboriaError { error, progress: Some(answer), .. }) if error == "already_started" => self.look_with(&answer, false),
            Err(error) => Err(error),
        }
    }

    /// The player takes the account's progress: the save here is copied and emptied, and the game puts
    /// the account's in it when it starts. The finds stay: one not sent yet is nowhere else.
    pub fn join(&self, answer: &Value) -> Result<Look, AlboriaError> {
        self.check_told()?;
        let here = self.here(answer)?;
        let now = progress::moment_in(answer).filter(|_| matches!(here.case, Case::Join | Case::ChooseOrJoin | Case::WentBack));
        let now = now.ok_or_else(changed)?;
        self.take(&here.active)?;
        self.backups.empty_after(&self.place(&here.active), BackupKind::BeforeAccount, Scope::Progress)?;
        save_accounts::end_start(&here.active.folder)?;
        save_accounts::confirm(&here.active.folder, self.account, now)?;
        self.look_with(answer, false)
    }

    /// The service has older progress than this computer saw, and the player keeps the save here: it starts
    /// the account's progress again, in the place of what the account has now.
    pub fn keep(&self, answer: &Value) -> Result<Look, AlboriaError> {
        self.check_told()?;
        let here = self.here(answer)?;
        if here.case != Case::WentBack {
            return Err(changed());
        }
        self.start_from(&here, progress::moment_in(answer))
    }

    /// The player leaves the save here for another account, and this one gets a new save.
    pub fn leave(&self, answer: &Value) -> Result<Look, AlboriaError> {
        if self.here(answer)?.case != Case::Choose || !save_accounts::can_hand_over(self.root, self.account)? {
            return Err(changed());
        }
        save_accounts::hand_over(self.root, self.account)?;
        self.look_with(answer, true)
    }

    /// Erases the account's progress and the save here, which is copied first. Nothing is erased here
    /// unless the service erased the account's.
    pub fn erase(&self, answer: &Value, pending: &mut PendingReset) -> Result<Look, AlboriaError> {
        let standing = progress::standing_in(answer).ok_or_else(unclear)?;
        let active = save_accounts::active(self.root, Some(self.account), Some(standing))?;
        save_accounts::ensure(&active)?;
        let place = Place { folder: active.folder.clone(), owner: active.player };
        let mut after = answer.clone();
        if let Some(now) = progress::moment_in(answer).filter(|_| standing != Standing::NotStarted) {
            // Known before the account's is erased: a game that runs on the save would not let it change.
            drop(save_files::lock(&place.folder)?);
            self.backups.create(&place, BackupKind::BeforeReset)?;
            let copied = save_files::print_of(&place.folder)?;
            let (mut body, first_copied) = pending.body(self.account, now, &copied).map_err(local)?;
            body["game"] = self.game.into();
            let later = |state: &Value| progress::moment_in(state).is_some_and(|after| after.started_at > now.started_at);
            after = match (self.send)(progress::RESET_ROUTE, &body) {
                Ok(answer) => answer,
                Err(AlboriaError { status: 409, error, progress: state, .. }) if error == "progress_reset" => {
                    pending.end();
                    // One that went out before and has a later generation after it was done, too long ago
                    // for the service to know it. It was about the save as it was copied then: with
                    // anything newer here, or for a reset that is new, the player is asked again.
                    let done = state.filter(|state| later(state) && first_copied.is_some());
                    let here = save_files::print_of(&place.folder)?;
                    *done.filter(|_| first_copied == Some(here)).ok_or_else(changed)?
                }
                Err(error) => {
                    if error.status == 409 {
                        pending.end();
                    }
                    return Err(error);
                }
            };
            // Only an answer that says it started again erases anything here.
            if !later(&after) || !matches!(progress::standing_in(&after), Some(Standing::Started { .. })) {
                return Err(unclear());
            }
            pending.end();
            if save_files::print_of(&place.folder)? == copied {
                self.backups.empty(&place, Scope::Reset)?;
            } else {
                self.backups.reset(&place)?;
            }
        } else {
            self.backups.reset(&place)?;
        }
        // A start with no answer would bring back what was erased.
        save_accounts::end_start(&active.folder)?;
        if is_confirmed(&active) && let Some(now) = progress::moment_in(&after) {
            save_accounts::confirm(&active.folder, self.account, now)?;
        }
        self.look_with(&after, true)
    }
}

/// The case of a save that goes with the account, `case` without looking at what this computer saw of the
/// account's progress (`record`). When the service has a generation that started earlier than that, it was
/// put back from a copy of its own: the player chooses, if the save holds progress and the service can take
/// it. The numbers say nothing of it: after that, two generations can have the same one, and the later one
/// a lower number. In the same generation there is nothing to ask: the game sends again what is missing. An
/// account left with no progress is one like any other, whatever was seen of it.
fn after_a_copy(case: Case, record: &Record, read: Option<&SaveRead>, answer: &Value) -> Case {
    let holds_progress = read.is_some_and(|read| read.state == SaveState::Progress);
    match (record.seen, progress::moment_in(answer)) {
        (Some(seen), Some(now)) if case == Case::Active && holds_progress && now.started_at < seen.started_at => {
            // Until the team says that it was put back, the save could not be kept: nothing is offered.
            if progress::takes_a_save_again(answer) { Case::WentBack } else { Case::Unknown }
        }
        _ => case,
    }
}

/// Whether `answer`, of a progress that started, says that `start` never arrived.
fn not_there_yet(start: &Start, empty_start: bool, answer: &Value) -> bool {
    match start.replaces {
        Some(replaces) => progress::moment_in(answer) == Some(replaces),
        None => empty_start && !start.is_empty(),
    }
}

/// Whether some save of `root` with files does not say whose it is.
pub fn some_unknown(root: &Path) -> std::io::Result<bool> {
    Ok(save_accounts::saves_in(root)?.iter().any(|save| save.owner == Owner::Unknown && save_accounts::holds_files(save)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::fs;

    use serde_json::json;

    use crate::save_files::disk::faults::{self, Fault};
    use crate::test_support::{TempFolder, example_files, files_in};

    const ANYA: u64 = 42;
    const LEVEL: &str = "B13EBABEBABEBABE/4D5308AB/00000001/PlayerStorage.dat/PlayerStorage.dat";

    /// What the stand-in service does with the next request that changes something.
    #[derive(Clone, Copy, PartialEq)]
    enum Reach {
        Whole,
        /// It never arrives.
        Lost,
        /// It arrives and its answer does not.
        AnswerLost,
        /// Something else answers with this.
        Other(&'static str),
        /// It is refused with this status and error.
        Refused(u16, &'static str),
        /// A start arrives and the copy after it does not.
        CopyLost,
        /// It arrives, and a game was opened meanwhile, or only during the copy.
        FindsAGame,
        CopyFindsAGame,
    }

    /// The service with one account, by the rules of its progress.
    struct Service {
        progress: RefCell<Value>,
        /// The start that made the progress: its request and whole body.
        start: RefCell<Option<Value>>,
        reach: Cell<Reach>,
        requests: RefCell<Vec<(String, Value)>>,
        /// The last reset it took, whole: its request erases nothing else.
        reset: RefCell<Option<Value>>,
        /// The last reset was too long ago to be known.
        forgets: Cell<bool>,
        /// The service's clock (ms): what starts after is later than anything before.
        clock: Cell<u64>,
        /// A start is taken without its experience.
        leaves_out: Cell<bool>,
        /// What happens on the computer while the next request is on its way.
        meanwhile: RefCell<Option<Box<dyn FnOnce()>>>,
    }

    impl Service {
        fn new(progress: Value) -> Self {
            Self { progress: RefCell::new(progress), start: RefCell::default(), reset: RefCell::default(), forgets: Cell::new(false), clock: Cell::new(500_000), reach: Cell::new(Reach::Whole), requests: RefCell::default(), leaves_out: Cell::new(false), meanwhile: RefCell::default() }
        }

        fn answer(&self) -> Value {
            self.progress.borrow().clone()
        }

        fn refusal(&self, error: &str) -> AlboriaError {
            AlboriaError { status: 409, progress: Some(Box::new(self.answer())), ..AlboriaError::local_error(error, "") }
        }

        fn change(&self, route: &str, body: &Value) -> Result<Value, AlboriaError> {
            let now = self.answer();
            let generation = now["generation"].as_u64().unwrap_or(0);
            // A generation is told by its number and by when it started.
            let of_now = body["generation"] == now["generation"] && body["started_at"] == now["started_at"];
            if route != progress::START_ROUTE && !body["started_at"].is_u64() {
                return Err(AlboriaError { status: 400, ..AlboriaError::local_error("bad_request", "") });
            }
            let new = |empty, values, achievements| {
                let time = self.clock.get().max(now["started_at"].as_u64().unwrap_or(0)) + 1000;
                self.clock.set(time);
                self.progress.replace(born(time, started(generation + 1, empty, values, achievements)));
            };
            if route == progress::COPY_ROUTE {
                if now["state"] == "none" {
                    return Err(self.refusal("not_started"));
                }
                if !of_now {
                    return Err(self.refusal("progress_reset"));
                }
                return Ok(json!({ "generation": generation, "saved_at": 1, "size": 1 }));
            }
            if route == progress::RESET_ROUTE {
                let last = self.reset.borrow().clone().filter(|last| !self.forgets.get() && last["request"] == body["request"]);
                if last.as_ref().is_some_and(|last| last["started_at"] == body["started_at"]) {
                    return Ok(now);
                }
                if last.is_some() && of_now {
                    return Err(self.refusal("request_reused"));
                }
                if now["state"] == "none" {
                    return Err(self.refusal("not_started"));
                }
                if !of_now {
                    return Err(self.refusal("progress_reset"));
                }
                self.reset.replace(Some(body.clone()));
                new(false, json!({}), json!({}));
                return Ok(self.answer());
            }
            assert_eq!(route, progress::START_ROUTE);
            let empty = body["empty"] == true;
            assert_eq!(empty, body.get("values").is_none(), "an empty start has no values, and another one has them");
            if let Some(start) = &*self.start.borrow()
                && start["request"] == body["request"]
            {
                return if start == body { Ok(now) } else { Err(self.refusal("request_reused")) };
            }
            // After it was put back from a copy, a save takes the place of the progress it names, once.
            let again = body["restored"] == true
                && now["restored_at"].is_number()
                && body["replaces"] == json!({ "generation": now["generation"], "revision": now["revision"] });
            if now["state"] == "started" && !again && (body["restored"] == true || now["empty_start"] != true || empty) {
                return Err(self.refusal("already_started"));
            }
            self.start.replace(Some(body.clone()));
            let part = |key: &str| body.get(key).cloned().unwrap_or(json!({}));
            new(empty, part("values"), part("achievements"));
            if self.leaves_out.get() {
                let mut progress = self.progress.borrow_mut();
                progress["values"]["persistent"]["527"] = json!(0);
                progress["undone"] = json!([{ "stream": body["stream"], "sequence": 0, "undone": true, "by": "system" }]);
            }
            Ok(self.answer())
        }

        fn send(&self, route: &str, body: &Value) -> Result<Value, AlboriaError> {
            assert!(body["game"].is_string(), "{route} without the build");
            self.requests.borrow_mut().push((route.to_owned(), body.clone()));
            if let Some(happens) = self.meanwhile.take() {
                happens();
            }
            let lost = || AlboriaError::local_error("network", "no connection");
            match self.reach.get() {
                Reach::Whole => self.change(route, body),
                Reach::Lost => Err(lost()),
                Reach::AnswerLost => {
                    let _ = self.change(route, body);
                    Err(lost())
                }
                Reach::Refused(status, error) => Err(AlboriaError { status, ..AlboriaError::local_error(error, "") }),
                Reach::CopyLost if route == progress::COPY_ROUTE => Err(lost()),
                Reach::CopyFindsAGame if route != progress::COPY_ROUTE => self.change(route, body),
                Reach::FindsAGame | Reach::CopyFindsAGame => {
                    let _ = self.change(route, body);
                    Err(SavesError::GameRunning("the game is running".into()).into())
                }
                Reach::CopyLost => self.change(route, body),
                Reach::Other(answer) => Ok(serde_json::from_str(answer).unwrap()),
            }
        }

        /// The bodies that went to `route`.
        fn bodies(&self, route: &str) -> Vec<Value> {
            self.requests.borrow().iter().filter(|(to, _)| to == route).map(|(_, body)| body.clone()).collect()
        }

        /// How many starts and resets were sent.
        fn sent(&self) -> usize {
            self.requests.borrow().iter().filter(|(to, _)| to != progress::COPY_ROUTE).count()
        }
    }

    fn none() -> Value {
        json!({ "state": "none" })
    }

    /// `answer` of a generation that started at `started_at`.
    fn born(started_at: u64, mut answer: Value) -> Value {
        answer["started_at"] = json!(started_at);
        answer
    }

    /// A generation of this number, each one later than those of lower numbers.
    fn started(generation: u64, empty_start: bool, values: Value, achievements: Value) -> Value {
        json!({
            "state": "started", "generation": generation, "revision": 1, "table": 2, "started_at": generation * 1_000_000, "started_on": "Windows",
            "empty_start": empty_start, "values": values, "achievements": achievements,
            "summary": { "level": 4, "chapters": { "campaign": { "done": 2, "total": 31 } }, "changed_at": 2000 },
        })
    }

    /// Progress another computer made, which this one's save does not have.
    fn others(empty_start: bool) -> Value {
        started(3, empty_start, json!({ "persistent": { "527": 9 } }), json!({}))
    }

    /// Reads the stand-in of a level: "empty" with no files, the word it holds when that is a state,
    /// an error for "unread", and progress otherwise.
    fn read(folder: &Path) -> Result<SaveRead, String> {
        let level = fs::read_to_string(folder.join(LEVEL)).ok();
        let word = level.as_deref().and_then(|text| text.split(' ').next());
        let state = match word {
            None => "empty",
            Some("unread") => return Err("no answer".into()),
            Some(word @ ("damaged" | "incomplete")) => word,
            Some(_) => "progress",
        };
        let xp = level.as_ref().map_or(0, String::len);
        let answer = json!({
            "table": 2, "state": state, "level": 47, "chapters": { "campaign": { "done": 21, "total": 31 } },
            "values": { "persistent": { "527": xp }, "profile": {}, "extras": {} }, "achievements": { "5": 0 },
        });
        progress::read_output(&progress::as_printed(&answer))
    }

    struct Case {
        root: TempFolder,
        store: Store,
        service: Service,
        told: Cell<bool>,
        game: RefCell<String>,
    }

    impl Case {
        fn new(name: &str, progress: Value) -> Self {
            let root = TempFolder::new(name);
            fs::create_dir_all(root.join("Saves")).unwrap();
            Self { store: Store::new(&root.join("app")), service: Service::new(progress), told: Cell::new(true), game: RefCell::new("0.8.2".into()), root }
        }

        /// With a save that nobody owns, marked `mark`.
        fn with_save(name: &str, progress: Value, mark: &str) -> Self {
            let case = Self::new(name, progress);
            case.play("", mark);
            case
        }

        /// Writes a save's files in `folder` of the saves folder, as playing does.
        fn play(&self, folder: &str, mark: &str) {
            for (path, text) in example_files(mark, true) {
                let file = self.saves().join(folder).join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, text).unwrap();
            }
        }

        fn saves(&self) -> std::path::PathBuf {
            self.root.join("Saves")
        }

        fn run<T>(&self, work: impl FnOnce(&AccountSave) -> T) -> T {
            self.run_as(ANYA, work)
        }

        fn run_as<T>(&self, account: u64, work: impl FnOnce(&AccountSave) -> T) -> T {
            let saves = self.saves();
            let send = |route: &str, body: &Value| self.service.send(route, body);
            work(&AccountSave {
                root: &saves,
                account,
                gamertag: "Anya Test",
                told: self.told.get(),
                game: &self.game.borrow(),
                backups: &self.store,
                read: &read,
                send: &send,
            })
        }

        fn look(&self) -> Result<Look, AlboriaError> {
            let answer = self.service.answer();
            self.run(|save| save.look(&answer))
        }

        fn choose(&self) -> Result<Look, AlboriaError> {
            let answer = self.service.answer();
            self.run(|save| save.choose(&answer))
        }

        fn join(&self) -> Result<Look, AlboriaError> {
            let answer = self.service.answer();
            self.run(|save| save.join(&answer))
        }

        fn erase(&self, pending: &mut PendingReset) -> Result<Look, AlboriaError> {
            let answer = self.service.answer();
            self.run(|save| save.erase(&answer, pending))
        }

        /// The files the player's progress is in, without what says whose the save is.
        fn files(&self) -> Vec<(String, String)> {
            files_in(&self.saves()).into_iter().filter(|(path, _)| !path.contains("azura-save")).collect()
        }

        /// The start that is not over.
        fn waiting(&self) -> Option<Start> {
            save_accounts::start_of(&self.saves(), ANYA).unwrap()
        }

        fn record(&self) -> save_accounts::Record {
            save_accounts::record_of(&self.saves())
        }

        fn is_file(&self, path: &str) -> bool {
            self.saves().join(path).is_file()
        }

        fn owner(&self) -> Owner {
            save_accounts::saves_in(&self.saves()).unwrap()[0].owner
        }

        /// Whether nothing is left of the save but, at most, its finds.
        fn emptied(&self) -> bool {
            case_files_without_finds(&self.files()).is_empty()
        }

        fn backups(&self) -> Vec<Option<BackupKind>> {
            self.store.list(&Place { folder: self.saves(), owner: Some(ANYA) }).iter().map(|backup| backup.kind).collect()
        }
    }

    fn case_files_without_finds(files: &[(String, String)]) -> Vec<&str> {
        files.iter().map(|(path, _)| path.as_str()).filter(|path| !path.starts_with("finds/")).collect()
    }

    const PROVISIONAL: Owner = Owner::Account { id: ANYA, confirmed: false };
    const CONFIRMED: Owner = Owner::Account { id: ANYA, confirmed: true };

    #[test]
    fn nothing_is_sent_or_replaced_without_a_clear_answer() {
        // Of a progress that does not say when it started, nothing can be told.
        let mut undated = others(true);
        undated.as_object_mut().unwrap().remove("started_at");
        for answer in [Value::Null, json!({}), json!({ "error": "server" }), json!({ "state": "started" }), undated, json!({ "state": "gone" })] {
            let case = Case::with_save("unclear", none(), "old");
            let before = files_in(&case.saves());
            assert!(case.run(|save| save.look(&answer)).is_err());
            assert!(case.run(|save| save.choose(&answer)).is_err());
            assert!(case.run(|save| save.join(&answer)).is_err());
            assert!(case.run(|save| save.erase(&answer, &mut PendingReset::default())).is_err());
            assert_eq!((case.service.sent(), files_in(&case.saves()), case.backups().len()), (0, before, 0), "{answer}");
        }
    }

    #[test]
    fn a_save_not_read_well_is_never_sent_or_replaced() {
        for (mark, shown) in [("damaged", Case_::Unreadable), ("incomplete", Case_::Unreadable), ("unread", Case_::Unknown)] {
            for progress in [none(), others(true)] {
                let case = Case::with_save("not-read", progress, mark);
                let before = case.files();
                assert_eq!(case.look().unwrap().case, shown);
                assert!(case.choose().is_err());
                assert!(case.join().is_err());
                assert_eq!((case.service.sent(), case.files()), (0, before), "{mark}");
            }
        }
    }

    #[test]
    fn an_account_and_a_save_with_nothing_start_together_once() {
        let case = Case::new("start-empty", none());
        let look = case.look().unwrap();
        assert_eq!((look.case, look.started_empty, case.owner()), (Case_::Active, true, CONFIRMED));
        assert_eq!(case.service.requests.borrow()[0].1["empty"], true);
        assert!(!case.look().unwrap().started_empty);
        assert_eq!(case.service.sent(), 1);
    }

    #[test]
    fn nothing_starts_by_itself_beside_a_save_of_an_unknown_owner() {
        let case = Case::with_save("start-unknown", none(), "old");
        fs::create_dir_all(case.saves().join("azura-save")).unwrap();
        fs::write(case.saves().join("azura-save/save.toml"), "format = 9\n").unwrap();
        assert_eq!(case.look().unwrap().case, Case_::Unknown);
        assert_eq!(case.service.sent(), 0);
    }

    #[test]
    fn a_chosen_save_becomes_the_accounts_after_a_copy() {
        let case = Case::with_save("choose", none(), "old");
        let before = case.files();
        assert_eq!(case.look().unwrap().case, Case_::Choose);
        assert_eq!((case.service.sent(), case.owner()), (0, PROVISIONAL));
        let look = case.choose().unwrap();
        assert_eq!((look.case, look.sending), (Case_::Active, Some(Sending::Saved)));
        assert_eq!((case.owner(), case.files()), (CONFIRMED, before));
        assert_eq!(case.backups(), [Some(BackupKind::BeforeAccount)]);
        assert_eq!(case.waiting(), None);
        // What is earned afterwards waits until the game sends it.
        case.play("", "older");
        assert_eq!(case.look().unwrap().sending, Some(Sending::Waiting));
        // It is chosen only once.
        assert!(case.choose().is_err());
        assert_eq!(case.service.sent(), 1);
    }

    #[test]
    fn a_start_without_an_answer_goes_again_as_the_same_one() {
        for reach in [Reach::Lost, Reach::Other("{}"), Reach::Other("null"), Reach::Other("{\"state\":\"none\"}")] {
            let case = Case::with_save("start-lost", none(), "old");
            let before = case.files();
            case.service.reach.set(reach);
            assert!(case.choose().is_err());
            assert_eq!((case.owner(), case.files()), (PROVISIONAL, before));
            // The player chose already: it goes again by itself, as it was, also once more was played.
            case.play("", "much older");
            assert!(case.look().is_err());
            case.service.reach.set(Reach::Whole);
            let look = case.look().unwrap();
            assert_eq!((look.case, look.sending, case.owner()), (Case_::Active, Some(Sending::Waiting), CONFIRMED));
            let bodies = case.service.bodies(progress::START_ROUTE);
            assert_eq!(bodies.len(), 3);
            assert!(bodies.iter().all(|body| *body == bodies[0]));
            assert_eq!((case.waiting(), case.backups().len()), (None, 1));
        }
    }

    #[test]
    fn a_start_that_arrived_without_its_answer_is_known_as_ours() {
        for played in [false, true] {
            let case = Case::with_save("answer-lost", none(), "old");
            case.service.reach.set(Reach::AnswerLost);
            assert!(case.choose().is_err());
            if played {
                case.play("", "older");
            }
            // Not known yet, and nothing is replaced meanwhile.
            assert!(case.look().is_err());
            case.service.reach.set(Reach::Whole);
            assert_eq!(case.look().unwrap().case, Case_::Active, "played: {played}");
            assert_eq!(case.owner(), CONFIRMED);
        }
    }

    #[test]
    fn an_empty_start_without_its_answer_takes_nobodys_place() {
        // It arrived, and the player played before the launcher knew.
        let case = Case::new("empty-lost", none());
        case.service.reach.set(Reach::AnswerLost);
        assert!(case.look().is_err());
        case.play("", "new");
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.look().unwrap().case, Case_::Active);
        // It did not, and another computer started with nothing: the player still has to choose.
        let case = Case::new("empty-lost-elsewhere", none());
        case.service.reach.set(Reach::Lost);
        assert!(case.look().is_err());
        case.play("", "new");
        case.service.progress.replace(others(true));
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.look().unwrap().case, Case_::ChooseOrJoin);
        assert_eq!(case.service.answer(), others(true));
    }

    #[test]
    fn a_save_chosen_elsewhere_meanwhile_wins() {
        let case = Case::with_save("elsewhere", none(), "old");
        let before = case.files();
        let shown = case.service.answer();
        case.service.progress.replace(others(false));
        let look = case.run(|save| save.choose(&shown)).unwrap();
        assert_eq!((look.case, look.account.unwrap().figures.level), (Case_::Join, Some(4)));
        assert_eq!((case.files(), case.service.answer()), (before, others(false)));
        assert_eq!((case.owner(), case.waiting()), (PROVISIONAL, None));
    }

    #[test]
    fn a_save_from_before_can_still_replace_an_empty_start() {
        let case = Case::with_save("replace-empty", others(true), "old");
        let before = case.files();
        assert_eq!(case.look().unwrap().case, Case_::ChooseOrJoin);
        assert_eq!(case.owner(), Owner::Nobody);
        assert_eq!(case.choose().unwrap().case, Case_::Active);
        assert_eq!((case.owner(), case.files(), case.service.answer()["empty_start"].clone()), (CONFIRMED, before, json!(false)));
    }

    #[test]
    fn joining_copies_the_save_and_leaves_an_empty_one() {
        for empty_start in [false, true] {
            let case = Case::with_save("join", others(empty_start), "old");
            save_accounts::mark(&case.saves(), ANYA, false).unwrap();
            let before = case.files();
            assert_eq!(case.look().unwrap().case, if empty_start { Case_::ChooseOrJoin } else { Case_::Join });
            assert_eq!(case.join().unwrap().case, Case_::Active);
            assert_eq!((case.owner(), case.service.sent()), (CONFIRMED, 0));
            // The finds stay: one that was not sent yet is nowhere else.
            assert_eq!(crate::save_files::list(&case.saves()).unwrap(), ["finds/4D5308AB.toml"]);
            assert_eq!(case.backups(), [Some(BackupKind::BeforeAccount)]);
            let place = Place { folder: case.saves(), owner: Some(ANYA) };
            case.store.restore(&place, &case.store.list(&place)[0].id).unwrap();
            assert_eq!(case.files(), before);
        }
    }

    #[test]
    fn the_save_nobody_owns_is_left_alone_by_an_account_with_progress() {
        let case = Case::with_save("left-alone", others(false), "old");
        let before = case.files();
        assert_eq!(case.look().unwrap().case, Case_::Active);
        assert_eq!((case.owner(), case.files()), (Owner::Nobody, before));
        assert!(case.join().is_err());
        assert_eq!(save_accounts::saves_in(&case.saves()).unwrap()[1].owner, CONFIRMED);
    }

    #[test]
    fn a_save_that_the_account_does_not_use_is_told_once_for_each_account() {
        const BAIRD: u64 = 77;
        let case = Case::with_save("other", others(false), "old");
        let before = case.files();
        let answer = case.service.answer();
        let told = |look: Look| look.other.map(|other| other.told);
        let look = case.look().unwrap();
        let other = look.other.clone().unwrap();
        assert_eq!((look.case, other.figures.level, other.figures.achievements, other.told), (Case_::Active, Some(47), 1, false));
        // Put off, it is told again; seen, never more with this account.
        assert_eq!(told(case.look().unwrap()), Some(false));
        assert_eq!(told(case.run(|save| save.saw_other(&answer)).unwrap()), Some(true));
        assert_eq!(told(case.look().unwrap()), Some(true));
        // Another account on this computer has not been told.
        assert_eq!(told(case.run_as(BAIRD, |save| save.look(&answer)).unwrap()), Some(false));
        // Nothing was sent, and that save is as it was.
        assert_eq!((case.service.sent(), case.owner(), case.files()), (0, Owner::Nobody, before));
        // It is gone with the save.
        for (path, _) in example_files("old", true) {
            fs::remove_file(case.saves().join(path)).unwrap();
        }
        assert_eq!(case.look().unwrap().other, None);
    }

    #[test]
    fn a_save_played_before_there_was_an_answer_is_told_when_it_comes() {
        let case = Case::with_save("other-late", others(false), "old");
        // With no connection the account plays the save that nobody owns.
        let offline = save_accounts::active(&case.saves(), Some(ANYA), None).unwrap();
        assert_eq!((offline.folder, offline.player), (case.saves(), None));
        case.play("", "played");
        let look = case.look().unwrap();
        assert_eq!((look.case, look.other.map(|other| other.told)), (Case_::Active, Some(false)));
    }

    #[test]
    fn no_other_save_is_told_where_there_is_none_to_play() {
        // Before the notice of what is sent nothing else is told.
        let case = Case::with_save("other-untold", others(false), "old");
        case.told.set(false);
        assert_eq!(case.look().unwrap().other, None);
        // The account's own save is no other, nor is one with nothing in it or that cannot be read well.
        let case = Case::with_save("other-own", none(), "old");
        assert_eq!(case.choose().unwrap().other, None);
        assert_eq!(case.look().unwrap().other, None);
        assert_eq!(Case::new("other-none", others(false)).look().unwrap().other, None);
        for mark in ["damaged", "incomplete", "unread"] {
            let look = Case::with_save("other-unread", others(false), mark).look().unwrap();
            assert_eq!((look.case, look.other), (Case_::Active, None), "{mark}");
        }
        // While the player still has a choice about that save, the question is another.
        assert_eq!(Case::with_save("other-choice", others(true), "old").look().unwrap().other, None);
    }

    #[test]
    fn a_failure_at_any_step_of_joining_or_erasing_leaves_the_save_whole() {
        for erasing in [false, true] {
            let mut failures = 0;
            for step in 0.. {
                let case = Case::with_save("faults", others(false), "old");
                save_accounts::mark(&case.saves(), ANYA, false).unwrap();
                let before = case.files();
                let answer = case.service.answer();
                let (result, reached) = faults::with(step, Fault::Once, || {
                    case.run(|save| if erasing { save.erase(&answer, &mut PendingReset::default()) } else { save.join(&answer) })
                });
                if !reached {
                    assert!(result.is_ok() && case.emptied());
                    break;
                }
                // Whole, or already copied and emptied when what fails comes after.
                if case.emptied() {
                    assert_eq!(case.backups().len(), 1);
                } else {
                    assert!(result.is_err());
                    assert_eq!(case.files(), before, "erasing: {erasing}, step {step}");
                }
                failures += 1;
            }
            assert!(failures > 20, "{failures}");
        }
    }

    #[test]
    fn erasing_needs_the_services_answer() {
        for reach in [Reach::Lost, Reach::Other("{}"), Reach::Other("{\"state\":\"none\"}"), Reach::AnswerLost] {
            let case = Case::with_save("erase-lost", others(false), "old");
            save_accounts::mark(&case.saves(), ANYA, true).unwrap();
            let before = case.files();
            case.service.reach.set(reach);
            assert!(case.erase(&mut PendingReset::default()).is_err());
            assert_eq!(case.files(), before);
        }
        // An answer of the same generation erased nothing.
        let case = Case::with_save("erase-same", others(false), "old");
        save_accounts::mark(&case.saves(), ANYA, true).unwrap();
        let before = case.files();
        let answer = others(false).to_string();
        case.service.reach.set(Reach::Other(Box::leak(answer.into_boxed_str())));
        assert!(case.erase(&mut PendingReset::default()).is_err());
        assert_eq!(case.files(), before);
    }

    #[test]
    fn erasing_clears_the_account_and_this_computer_after_a_copy() {
        let case = Case::with_save("erase", others(false), "old");
        save_accounts::mark(&case.saves(), ANYA, true).unwrap();
        let mut pending = PendingReset::default();
        case.service.reach.set(Reach::Lost);
        assert!(case.erase(&mut pending).is_err());
        case.service.reach.set(Reach::Whole);
        let look = case.erase(&mut pending).unwrap();
        assert_eq!((look.case, case.service.answer()["generation"].clone()), (Case_::Active, json!(4)));
        assert!(crate::save_files::list(&case.saves()).unwrap().is_empty());
        assert_eq!((case.owner(), case.service.answer()["empty_start"].clone()), (CONFIRMED, json!(false)));
        assert!(case.backups().iter().all(|kind| *kind == Some(BackupKind::BeforeReset)));
        let requests = case.service.requests.borrow();
        assert_eq!((requests.len(), &requests[0]), (2, &requests[1]));
    }

    #[test]
    fn erasing_before_the_account_has_progress_only_clears_this_computer() {
        let case = Case::with_save("erase-none", none(), "old");
        let look = case.erase(&mut PendingReset::default()).unwrap();
        assert!(crate::save_files::list(&case.saves()).unwrap().is_empty());
        assert_eq!((look.case, case.backups().len()), (Case_::Active, 1));
        assert!(case.service.requests.borrow().iter().all(|(route, _)| route == progress::START_ROUTE));
    }

    #[test]
    fn nothing_is_sent_until_the_player_was_told() {
        // With something to choose, with nothing, and with progress of the account's to go on from.
        for (progress, mark) in [(none(), Some("old")), (none(), None), (others(true), Some("old")), (others(false), None)] {
            let case = Case::new("not-told", progress.clone());
            if let Some(mark) = mark {
                case.play("", mark);
            }
            case.told.set(false);
            for _ in 0..2 {
                let look = case.look().unwrap();
                assert!(look.needs_telling && !look.started_empty);
            }
            assert!(case.choose().is_err() && case.join().is_err());
            assert!(case.service.requests.borrow().is_empty(), "{progress}");
            assert_ne!(case.owner(), CONFIRMED);
            assert_eq!((case.service.answer(), case.backups().len()), (progress, 0));
            // Once told, it goes on from there.
            case.told.set(true);
            assert!(!case.look().unwrap().needs_telling);
        }
        // A start that has no answer waits for it too.
        let case = Case::with_save("not-told-waiting", none(), "old");
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        case.told.set(false);
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.look().unwrap().case, Case_::Choose);
        assert_eq!(case.service.requests.borrow().len(), 1);
    }

    #[test]
    fn the_first_copy_goes_after_the_start_with_only_its_files() {
        let case = Case::with_save("first-copy", none(), "old");
        crate::test_support::example_save(&case.saves(), "old", true);
        fs::remove_dir_all(case.saves().join("players")).unwrap();
        case.look().unwrap();
        case.choose().unwrap();
        let routes: Vec<_> = case.service.requests.borrow().iter().map(|(route, _)| route.clone()).collect();
        assert_eq!(routes, [progress::START_ROUTE, progress::COPY_ROUTE]);
        let body = &case.service.bodies(progress::COPY_ROUTE)[0];
        assert_eq!((&body["generation"], &body["started_at"]), (&json!(1), &case.service.answer()["started_at"]));
        let names: Vec<_> = body["files"].as_object().unwrap().keys().map(String::as_str).collect();
        let whole = [
            "PlayerStorage.dat",
            "achievements/4D5308AB-raams-shadow.txt",
            "achievements/4D5308AB.toml",
            "profile/63E83FFF",
        ];
        assert_eq!(names, whole);
        assert!(!body.to_string().contains("Anya"));
        assert_eq!((case.record().generation, case.is_file(save_accounts::BASE_FILE)), (Some(1), true));
        // An empty start has nothing to copy.
        let case = Case::new("no-copy", none());
        case.look().unwrap();
        assert!(case.service.bodies(progress::COPY_ROUTE).is_empty());
        assert_eq!((case.record().generation, case.waiting()), (Some(1), None));
    }

    #[test]
    fn a_copy_that_does_not_arrive_goes_again_and_stops_nothing() {
        let case = Case::with_save("copy-lost", none(), "old");
        case.service.reach.set(Reach::CopyLost);
        assert_eq!(case.choose().unwrap().case, Case_::Active);
        assert_eq!(case.owner(), CONFIRMED);
        // What is played meanwhile is not in it: it is the copy of what the start sent.
        case.play("", "older");
        assert_eq!(case.look().unwrap().case, Case_::Active);
        case.service.reach.set(Reach::Whole);
        case.look().unwrap();
        let copies = case.service.bodies(progress::COPY_ROUTE);
        assert_eq!(copies.len(), 3);
        assert!(copies.iter().all(|copy| *copy == copies[0]));
        assert_eq!((case.waiting(), case.service.sent()), (None, 1));
        // One of a generation that is over is not sent for ever.
        let case = Case::with_save("copy-over", none(), "old");
        case.service.reach.set(Reach::CopyLost);
        case.choose().unwrap();
        case.service.reach.set(Reach::Whole);
        case.service.progress.replace(others(false));
        case.look().unwrap();
        assert_eq!(case.waiting(), None);
    }

    #[test]
    fn with_the_service_off_the_start_waits_as_it_was() {
        // Off, without its table, a table it does not know yet, a session that ran out, too many requests.
        let refusals = [(404, "not_found"), (404, "progress_off"), (503, "progress_off"), (503, "not_available"), (409, "table_unknown"), (401, "unauthorized"), (429, "too_many")];
        for (status, error) in refusals {
            let case = Case::with_save("service-off", none(), "old");
            let before = case.files();
            case.service.reach.set(Reach::Refused(status, error));
            assert_eq!(case.choose().unwrap_err().error, error);
            let waiting = case.waiting().unwrap();
            assert!(case.look().is_err());
            assert_eq!((case.waiting(), case.owner(), case.files()), (Some(waiting.clone()), PROVISIONAL, before));
            case.service.reach.set(Reach::Whole);
            assert_eq!(case.look().unwrap().case, Case_::Active);
            assert_eq!(case.service.bodies(progress::START_ROUTE).last(), waiting.body.as_ref());
        }
        // Refused for what it is: it does not go again by itself.
        for (status, error) in [(400, "bad_request"), (400, "unknown_value"), (409, "stream_used")] {
            let case = Case::with_save("service-refuses", none(), "old");
            case.service.reach.set(Reach::Refused(status, error));
            assert!(case.choose().is_err());
            assert_eq!((case.waiting(), case.is_file(save_accounts::BASE_FILE)), (None, false));
            assert_eq!(case.look().unwrap().case, Case_::Choose);
            assert_eq!(case.service.sent(), 1);
        }
    }

    #[test]
    fn a_save_replaced_while_its_start_waits_is_asked_about_again() {
        let case = Case::with_save("replaced-waiting", none(), "old");
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        let place = Place { folder: case.saves(), owner: Some(ANYA) };
        case.play("", "played");
        case.store.restore(&place, &case.store.list(&place)[0].id).unwrap();
        assert!(!case.is_file(save_accounts::BASE_FILE));
        case.service.reach.set(Reach::Whole);
        assert_eq!((case.look().unwrap().case, case.waiting(), case.service.sent()), (Case_::Choose, None, 1));
        // One that had arrived is ours all the same, with no values shared by the save and the account.
        let case = Case::with_save("replaced-arrived", none(), "old");
        case.service.reach.set(Reach::AnswerLost);
        assert!(case.choose().is_err());
        let place = Place { folder: case.saves(), owner: Some(ANYA) };
        case.store.reset(&place).unwrap();
        case.service.reach.set(Reach::Whole);
        assert_eq!((case.look().unwrap().case, case.owner()), (Case_::Active, CONFIRMED));
        assert!(!case.is_file(save_accounts::BASE_FILE));
    }

    #[test]
    fn a_start_that_cannot_be_read_is_not_replaced_by_another() {
        let case = Case::with_save("start-damaged", none(), "old");
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        fs::write(case.saves().join("azura-save/start.json"), "{\"format\":1").unwrap();
        case.service.reach.set(Reach::Whole);
        assert!(case.look().is_err() && case.choose().is_err());
        assert_eq!(case.service.sent(), 1);
    }

    /// The account's progress at `generation` and `revision`, as another computer left it.
    fn at(generation: u64, revision: u64, restored: bool) -> Value {
        let mut answer = started(generation, false, json!({ "persistent": { "527": 1 } }), json!({}));
        answer["revision"] = json!(revision);
        answer["restored_at"] = if restored { json!(5000) } else { Value::Null };
        answer
    }

    /// A save that goes with the account, which this computer saw at the generation 3.
    fn joined(name: &str) -> Case {
        let case = Case::with_save(name, none(), "old");
        case.choose().unwrap();
        case.service.progress.replace(at(3, 9, false));
        case.service.clock.set(9_000_000);
        assert_eq!(case.look().unwrap().case, Case_::Active);
        assert_eq!(case.record().seen, Some(Moment { started_at: 3_000_000, revision: 9, generation: 3 }));
        case
    }

    #[test]
    fn an_older_revision_of_the_same_generation_asks_nothing() {
        let case = joined("back-same");
        let (before, sent) = (case.files(), case.service.sent());
        case.service.progress.replace(at(3, 5, true));
        assert_eq!(case.look().unwrap().case, Case_::Active);
        let answer = case.service.answer();
        assert!(case.run(|save| save.keep(&answer)).is_err() && case.join().is_err());
        assert_eq!((case.files(), case.service.sent()), (before, sent));
    }

    #[test]
    fn an_older_generation_asks_which_progress_to_keep_once_it_can_be_chosen() {
        // Until the team says that the service was put back, nothing is offered nor done.
        let case = joined("back-waits");
        let (before, sent) = (case.files(), case.service.sent());
        case.service.progress.replace(at(2, 40, false));
        assert_eq!(case.look().unwrap().case, Case_::Unknown);
        let answer = case.service.answer();
        assert!(case.run(|save| save.keep(&answer)).is_err() && case.join().is_err());
        assert_eq!((case.files(), case.service.sent()), (before.clone(), sent));
        // The one here takes the place of the account's, which the start names.
        case.service.progress.replace(at(2, 40, true));
        let look = case.look().unwrap();
        assert_eq!((look.case, look.account.is_some(), look.here.is_some()), (Case_::WentBack, true, true));
        let answer = case.service.answer();
        assert_eq!(case.run(|save| save.keep(&answer)).unwrap().case, Case_::Active);
        let body = case.service.bodies(progress::START_ROUTE).pop().unwrap();
        assert_eq!((&body["restored"], &body["replaces"]), (&json!(true), &json!({ "generation": 2, "revision": 40 })));
        assert_eq!((case.files(), case.record().generation), (before, Some(3)));
        assert_eq!(case.look().unwrap().case, Case_::Active);
        // The account's: the save here is copied first.
        let case = joined("back-joins");
        case.service.progress.replace(at(2, 40, true));
        assert_eq!(case.join().unwrap().case, Case_::Active);
        assert!(case.emptied());
        assert_eq!((case.backups().len(), case.look().unwrap().case), (2, Case_::Active));
    }

    #[test]
    fn records_marked_with_a_start_that_was_given_up_go_in_the_next() {
        let file = |whose: &str| json!({ "format": 1, "for": whose, "best": { "horde": { "mp_map": { "casual": { "wave": 5, "score": 7 } } }, "beast": {} }, "waiting": [], "match": null });
        let case = Case::with_save("records-given-up", none(), "old");
        wave_records::write_for_tests(&case.saves(), &file(""));
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        let first = case.waiting().unwrap().body.unwrap()["stream"].as_str().unwrap().to_owned();
        // The game ran meanwhile, and the service then says that it will never take that start. Twice.
        wave_records::write_for_tests(&case.saves(), &file(&first));
        case.service.reach.set(Reach::Refused(400, "bad_request"));
        assert!(case.look().is_err() && case.waiting().is_none());
        assert_eq!(case.record().given_up, [first.clone()]);
        assert!(case.choose().is_err() && case.waiting().is_none());
        assert_eq!(case.record().given_up.len(), 2);
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.choose().unwrap().case, Case_::Active);
        let bodies = case.service.bodies(progress::START_ROUTE);
        let last = bodies.last().unwrap();
        assert!(last["stream"] != first.as_str() && bodies.iter().all(|body| body["records"] == last["records"]), "{bodies:?}");
        assert_eq!(last["records"], json!([{ "mode": "horde", "map": "mp_map", "difficulty": "casual", "wave": 5, "score": 7 }]));
        // Once the save goes with a progress they are of no use.
        assert!(case.record().given_up.is_empty());
        // Those of a start that is not this save's are not its own.
        let case = Case::with_save("records-of-another-start", none(), "old");
        wave_records::write_for_tests(&case.saves(), &file(&first));
        case.choose().unwrap();
        assert!(case.service.bodies(progress::START_ROUTE)[0].get("records").is_none());
    }

    #[test]
    fn records_marked_with_a_start_that_was_given_up_go_with_a_save_left_for_another_account() {
        const BAIRD: u64 = 77;
        let case = Case::with_save("records-left", none(), "old");
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        let stream = case.waiting().unwrap().body.unwrap()["stream"].as_str().unwrap().to_owned();
        // A match is played while the start has no answer, and the service then refuses that start for good.
        let best = json!({ "horde": { "mp_map": { "casual": { "wave": 5, "score": 7 } } }, "beast": {} });
        wave_records::write_for_tests(&case.saves(), &json!({ "format": 1, "for": stream, "best": best, "waiting": [], "match": null }));
        case.service.reach.set(Reach::Refused(400, "bad_request"));
        assert!(case.look().is_err() && case.waiting().is_none());
        case.service.reach.set(Reach::Whole);
        let answer = none();
        case.run(|save| save.leave(&answer)).unwrap();
        assert_eq!((case.owner(), case.record().given_up), (Owner::Nobody, vec![stream]));
        // The account that comes next starts its progress from that save.
        case.service.progress.replace(none());
        case.run_as(BAIRD, |save| save.look(&answer)).unwrap();
        case.run_as(BAIRD, |save| save.choose(&answer)).unwrap();
        assert_eq!(case.owner(), Owner::Account { id: BAIRD, confirmed: true });
        let bodies = case.service.bodies(progress::START_ROUTE);
        assert_eq!(bodies.last().unwrap()["records"], json!([{ "mode": "horde", "map": "mp_map", "difficulty": "casual", "wave": 5, "score": 7 }]));
        assert!(case.record().given_up.is_empty());
    }

    #[test]
    fn a_save_kept_in_the_place_of_the_account_carries_the_records_it_had_with_its_own_progress() {
        let best = json!({ "horde": { "mp_map": { "casual": { "wave": 5, "score": 7 } } }, "beast": {} });
        let joined = || joined("back-records");
        let own = joined().record().started_at.unwrap();
        assert!(own != 2_000_000);
        // The account went back to a generation that started at 2000000, another than the save's.
        for (whose, goes) in [(String::new(), true), (own.to_string(), true), ("2000000".into(), false), ((own + 1).to_string(), false)] {
            let case = joined();
            assert_eq!(case.record().started_at, Some(own));
            wave_records::write_for_tests(&case.saves(), &json!({ "format": 1, "for": whose, "best": best, "waiting": [], "match": null }));
            case.service.progress.replace(at(2, 40, true));
            let answer = case.service.answer();
            assert_eq!(case.run(|save| save.keep(&answer)).unwrap().case, Case_::Active);
            let body = case.service.bodies(progress::START_ROUTE).pop().unwrap();
            assert_eq!((&body["restored"], body.get("records").is_some()), (&json!(true), goes), "{whose}");
        }
        // A start that takes no progress's place carries none of a progress.
        let case = Case::with_save("records-of-a-progress", none(), "old");
        wave_records::write_for_tests(&case.saves(), &json!({ "format": 1, "for": "3000000", "best": best, "waiting": [], "match": null }));
        case.choose().unwrap();
        assert!(case.service.bodies(progress::START_ROUTE)[0].get("records").is_none());
    }

    #[test]
    fn a_later_generation_is_known_by_when_it_started_and_not_by_its_number() {
        // Another computer started again after a backup: the service's number is lower than the one here,
        // or the same, and its generation is later. The save goes on with it, and nothing is asked.
        for generation in [1, 3] {
            let case = joined("later-number");
            let (before, sent) = (case.files(), case.service.sent());
            let now = born(4_000_000, at(generation, 1, true));
            case.service.progress.replace(now.clone());
            let look = case.look().unwrap();
            assert_eq!((look.case, case.record().seen), (Case_::Active, progress::moment_in(&now)), "{generation}");
            assert!(case.run(|save| save.keep(&now)).is_err() && case.join().is_err());
            assert_eq!((case.files(), case.service.sent()), (before, sent));
        }
        // The same number or a higher one that started earlier is the older progress.
        for generation in [3, 7] {
            let case = joined("earlier-number");
            let (before, sent) = (case.files(), case.service.sent());
            case.service.progress.replace(born(2_500_000, at(generation, 40, false)));
            assert_eq!(case.look().unwrap().case, Case_::Unknown);
            assert_eq!((case.files(), case.service.sent()), (before, sent));
            case.service.progress.replace(born(2_500_000, at(generation, 40, true)));
            assert_eq!(case.look().unwrap().case, Case_::WentBack);
            // What was seen stays until the player chooses, and the choice is known by its own start.
            assert_eq!(case.record().seen, Some(Moment { started_at: 3_000_000, revision: 9, generation: 3 }));
            let answer = case.service.answer();
            assert_eq!(case.run(|save| save.keep(&answer)).unwrap().case, Case_::Active);
            let (record, now) = (case.record(), case.service.answer());
            assert_eq!((json!(record.generation), json!(record.started_at)), (now["generation"].clone(), now["started_at"].clone()));
            assert_eq!(record.seen, progress::moment_in(&now));
        }
    }

    #[test]
    fn an_empty_save_goes_with_the_earlier_generation_it_goes_on_from() {
        let case = joined("back-emptied");
        case.join().unwrap_err();
        case.store.empty(&Place { folder: case.saves(), owner: Some(ANYA) }, Scope::Progress).unwrap();
        // One not seen before goes with it only once the game has taken it.
        let own = case.record().started_at;
        assert_eq!((case.look().unwrap().case, case.record().started_at), (Case_::Active, own));
        let now = born(1000, at(5, 40, false));
        case.service.progress.replace(now.clone());
        assert_eq!(case.look().unwrap().case, Case_::Active);
        let record = case.record();
        assert_eq!((record.generation, record.started_at, record.seen), (Some(5), Some(1000), progress::moment_in(&now)));
    }

    #[test]
    fn a_copy_of_a_generation_that_was_replaced_by_one_of_its_number_is_over() {
        let case = Case::with_save("copy-same-number", none(), "old");
        case.service.reach.set(Reach::CopyLost);
        case.choose().unwrap();
        let first = case.service.answer();
        case.service.progress.replace(born(8_000_000, first.clone()));
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.look().unwrap().case, Case_::Active);
        // It says of which one it is, and the service does not take it for the other's.
        let copies = case.service.bodies(progress::COPY_ROUTE);
        assert_eq!((copies.len(), &copies[0]), (2, &copies[1]));
        assert_eq!((&copies[1]["generation"], &copies[1]["started_at"]), (&first["generation"], &first["started_at"]));
        assert_eq!(case.waiting(), None);
    }

    #[test]
    fn a_reset_erases_only_the_generation_the_player_saw() {
        // Meanwhile another one with the same number took its place.
        let case = joined("reset-same-number");
        let (before, shown) = (case.files(), case.service.answer());
        case.service.progress.replace(born(4_000_000, at(3, 1, false)));
        let mut pending = PendingReset::default();
        assert_eq!(case.run(|save| save.erase(&shown, &mut pending)).unwrap_err().error, "progressChanged");
        assert_eq!((case.files(), case.service.answer()), (before.clone(), born(4_000_000, at(3, 1, false))));
        // Asked about that one, it is another reset.
        assert_eq!(case.erase(&mut pending).unwrap().case, Case_::Active);
        let resets = case.service.bodies(progress::RESET_ROUTE);
        assert_eq!((&resets[0]["started_at"], &resets[1]["started_at"]), (&json!(3_000_000), &json!(4_000_000)));
        assert_ne!(resets[0]["request"], resets[1]["request"]);
        assert!(case.emptied());
        // An answer with a higher number that did not start later erased nothing.
        let case = joined("reset-number");
        let answer = born(3_000_000, at(4, 1, false)).to_string();
        case.service.reach.set(Reach::Other(Box::leak(answer.into_boxed_str())));
        assert!(case.erase(&mut PendingReset::default()).is_err());
        assert_eq!(case.files(), before);
        // One with a lower number that did, erased it.
        let case = joined("reset-lower-number");
        let answer = born(5_000_000, at(1, 1, false)).to_string();
        case.service.reach.set(Reach::Other(Box::leak(answer.into_boxed_str())));
        case.erase(&mut PendingReset::default()).unwrap();
        assert!(case.emptied());
        assert_eq!((case.record().generation, case.record().started_at), (Some(1), Some(5_000_000)));
    }

    #[test]
    fn a_reset_whose_answer_was_lost_is_not_done_twice() {
        let case = joined("reset-repeated");
        let shown = case.service.answer();
        let mut pending = PendingReset::default();
        case.service.reach.set(Reach::AnswerLost);
        assert!(case.run(|save| save.erase(&shown, &mut pending)).is_err());
        assert!(!case.emptied());
        let erased = case.service.answer();
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.run(|save| save.erase(&shown, &mut pending)).unwrap().case, Case_::Active);
        let resets = case.service.bodies(progress::RESET_ROUTE);
        assert_eq!((resets.len(), &resets[0]), (2, &resets[1]));
        assert_eq!((case.service.answer(), case.emptied()), (erased.clone(), true));
        assert_eq!(json!(case.record().started_at), erased["started_at"]);
        // The next one is another, also with the one before still known.
        assert_eq!(case.erase(&mut pending).unwrap().case, Case_::Active);
        let resets = case.service.bodies(progress::RESET_ROUTE);
        assert_ne!(resets[2]["request"], resets[1]["request"]);
    }

    #[test]
    fn a_reset_done_too_long_ago_to_be_known_erases_only_the_save_it_was_about() {
        for played in [false, true] {
            let case = joined("reset-forgotten");
            let shown = case.service.answer();
            let mut pending = PendingReset::default();
            case.service.reach.set(Reach::AnswerLost);
            assert!(case.run(|save| save.erase(&shown, &mut pending)).is_err());
            case.service.reach.set(Reach::Whole);
            case.service.forgets.set(true);
            if played {
                case.play("", "much newer");
            }
            let before = case.files();
            let erased = case.service.answer();
            let again = case.run(|save| save.erase(&shown, &mut pending));
            assert_eq!(case.service.answer(), erased);
            if played {
                assert_eq!(again.unwrap_err().error, "progressChanged");
                assert_eq!((case.files(), case.look().unwrap().case), (before, Case_::Active));
            } else {
                assert_eq!(again.unwrap().case, Case_::Active);
                assert!(case.emptied());
                assert_eq!(json!(case.record().started_at), erased["started_at"]);
            }
        }
    }

    #[test]
    fn a_save_kept_after_a_copy_goes_again_until_it_is_answered() {
        // It arrives and its answer does not: the same one goes again.
        let case = joined("back-lost");
        case.service.progress.replace(at(2, 40, true));
        let answer = case.service.answer();
        case.service.reach.set(Reach::AnswerLost);
        assert!(case.run(|save| save.keep(&answer)).is_err());
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.look().unwrap().case, Case_::Active);
        let bodies = case.service.bodies(progress::START_ROUTE);
        assert_eq!(bodies[1], bodies[2]);
        // It never arrived, and another save was put here: that one is not sent in its name.
        let case = joined("back-replaced");
        case.service.progress.replace(at(2, 40, true));
        case.service.reach.set(Reach::Lost);
        assert!(case.run(|save| save.keep(&answer)).is_err());
        case.store.empty(&Place { folder: case.saves(), owner: Some(ANYA) }, Scope::Whole).unwrap();
        case.play("", "a restored one");
        case.service.reach.set(Reach::Whole);
        let sent = case.service.sent();
        assert_eq!((case.look().unwrap().case, case.service.sent(), case.waiting()), (Case_::WentBack, sent, None));
        // Another computer sent something meanwhile: the player is asked again, about what there is now.
        let case = joined("back-moved");
        case.service.progress.replace(at(2, 41, true));
        assert_eq!(case.run(|save| save.keep(&answer)).unwrap().case, Case_::WentBack);
        assert_eq!((case.service.answer(), case.waiting()), (at(2, 41, true), None));
    }

    #[test]
    fn an_account_left_with_no_progress_starts_as_any_other() {
        let case = joined("back-none");
        case.service.progress.replace(none());
        let look = case.look().unwrap();
        assert_eq!((look.case, look.account, look.can_leave), (Case_::Choose, None, false));
        assert!(case.join().is_err() && case.run(|save| save.keep(&none())).is_err());
        assert_eq!(case.choose().unwrap().case, Case_::Active);
        let bodies = case.service.bodies(progress::START_ROUTE);
        let (first, body) = (&bodies[0], &bodies[1]);
        assert!(body.get("restored").is_none() && body.get("replaces").is_none());
        assert!(body["request"] != first["request"] && body["stream"] != first["stream"]);
        // What was seen before is forgotten with it.
        assert_eq!((case.record().generation, case.record().seen), (Some(1), progress::moment_in(&case.service.answer())));
        // An empty save starts from nothing by itself.
        let case = joined("back-empty");
        case.service.progress.replace(none());
        case.store.reset(&Place { folder: case.saves(), owner: Some(ANYA) }).unwrap();
        let look = case.look().unwrap();
        assert_eq!((look.case, look.started_empty, case.record().generation), (Case_::Active, true, Some(1)));
    }

    #[test]
    fn a_notice_whose_step_fails_is_shown_again_and_nothing_is_sent_meanwhile() {
        // The start never arrives, or arrives without its answer.
        for reach in [Reach::Lost, Reach::AnswerLost] {
            let case = Case::new("told", none());
            let paths = SettingsPaths::new(&case.root.join("settings"));
            let step = |telling| {
                let answer = case.service.answer();
                with_told(&paths, ANYA, telling, |told| {
                    case.told.set(told);
                    case.run(|save| save.look(&answer))
                })
            };
            case.service.reach.set(reach);
            assert!(step(true).is_err());
            assert_eq!((paths.progress_told(ANYA).unwrap(), case.service.sent()), (false, 1));
            // With the service back, only the notice brings the start again.
            case.service.reach.set(Reach::Whole);
            assert!(step(false).unwrap().needs_telling);
            assert_eq!((paths.progress_told(ANYA).unwrap(), case.service.requests.borrow().len()), (false, 1));
            assert_eq!(step(true).unwrap().case, Case_::Active);
            assert!(paths.progress_told(ANYA).unwrap() && !step(false).unwrap().needs_telling);
            assert_eq!(case.service.sent(), 2);
        }
    }

    #[test]
    fn every_write_says_which_build_it_is_of() {
        let case = Case::with_save("game", none(), "old");
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        // The launcher is updated before the start is answered: the start is the same, whole.
        case.game.replace("0.8.3".into());
        case.service.reach.set(Reach::Whole);
        case.look().unwrap();
        case.erase(&mut PendingReset::default()).unwrap();
        let games = |route| case.service.bodies(route).iter().map(|body| body["game"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(games(progress::START_ROUTE), ["0.8.2", "0.8.2"]);
        assert_eq!((games(progress::COPY_ROUTE), games(progress::RESET_ROUTE)), (vec!["0.8.3".to_owned()], vec!["0.8.3".to_owned()]));
    }

    #[test]
    fn a_development_build_keeps_everything_and_does_not_repeat_its_start() {
        for mark in [Some("old"), None] {
            let case = Case::new("dev-start", none());
            if let Some(mark) = mark {
                case.play("", mark);
            }
            let before = case.files();
            case.game.replace("0.8.2-dev".into());
            case.service.reach.set(Reach::Refused(403, "dev_build"));
            // The player's choice fails as such; a start of the launcher's own is not an error.
            if mark.is_some() {
                assert_eq!(case.choose().unwrap_err().error, "dev_build");
            } else {
                assert_eq!(case.look().unwrap().case, Case_::Unknown);
            }
            let shown = if mark.is_some() { Case_::Choose } else { Case_::Unknown };
            for _ in 0..2 {
                assert_eq!(case.look().unwrap().case, shown);
            }
            assert_eq!((case.service.requests.borrow().len(), case.files(), case.owner()), (1, before, PROVISIONAL));
            assert!(case.waiting().is_some());
            // A release starts with a body of its own, and only after the player chooses again.
            case.game.replace("0.8.2".into());
            case.service.reach.set(Reach::Whole);
            let look = case.look().unwrap();
            if mark.is_some() {
                assert_eq!((look.case, case.service.sent()), (Case_::Choose, 1));
                case.choose().unwrap();
            }
            assert_eq!((case.look().unwrap().case, case.owner(), case.waiting()), (Case_::Active, CONFIRMED, None));
            assert_eq!(case.service.bodies(progress::START_ROUTE)[1]["game"], "0.8.2");
        }
    }

    #[test]
    fn a_start_repeated_by_itself_stops_at_a_refused_build() {
        let case = Case::with_save("dev-repeated", none(), "old");
        case.game.replace("0.8.2-dev".into());
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        case.service.reach.set(Reach::Refused(403, "dev_build"));
        for _ in 0..3 {
            assert_eq!(case.look().unwrap().case, Case_::Choose);
        }
        assert_eq!(case.service.sent(), 2);
        // The player may still ask for it.
        assert_eq!(case.choose().unwrap_err().error, "dev_build");
        assert_eq!(case.service.sent(), 3);
    }

    #[test]
    fn a_copy_refused_to_a_development_build_waits_for_another_one() {
        let case = Case::with_save("dev-copy", none(), "old");
        case.service.reach.set(Reach::CopyLost);
        case.choose().unwrap();
        case.game.replace("0.8.2-dev".into());
        case.service.reach.set(Reach::Refused(403, "dev_build"));
        for _ in 0..3 {
            assert_eq!(case.look().unwrap().case, Case_::Active);
        }
        assert_eq!(case.service.bodies(progress::COPY_ROUTE).len(), 2);
        assert!(case.waiting().is_some());
        case.game.replace("0.8.2".into());
        case.service.reach.set(Reach::Whole);
        case.look().unwrap();
        let copies = case.service.bodies(progress::COPY_ROUTE);
        assert_eq!((copies.len(), copies[2]["files"] == copies[0]["files"], case.waiting()), (3, true, None));
    }

    #[test]
    fn a_reset_refused_to_a_development_build_erases_nothing() {
        let case = joined("dev-reset");
        let (before, progress) = (case.files(), case.service.answer());
        case.game.replace("0.8.2-dev".into());
        case.service.reach.set(Reach::Refused(403, "dev_build"));
        assert_eq!(case.erase(&mut PendingReset::default()).unwrap_err().error, "dev_build");
        case.look().unwrap();
        assert_eq!((case.files(), case.service.answer(), case.service.bodies(progress::RESET_ROUTE).len()), (before, progress, 1));
    }

    #[test]
    fn a_restored_save_is_the_one_that_is_sent() {
        let case = Case::with_save("restored-sent", none(), "old");
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        case.service.reach.set(Reach::Whole);
        // Another computer starts from nothing meanwhile, and the player puts another save here.
        case.service.progress.replace(started(1, true, json!({}), json!({})));
        case.store.reset(&Place { folder: case.saves(), owner: Some(ANYA) }).unwrap();
        case.play("", "a much longer restored save");
        assert_eq!((case.look().unwrap().case, case.waiting()), (Case_::ChooseOrJoin, None));
        let shown = read(&case.saves()).unwrap().start_body(false, &[]).unwrap().unwrap();
        case.choose().unwrap();
        assert_eq!(case.service.bodies(progress::START_ROUTE).pop().unwrap()["values"], shown["values"]);
    }

    #[test]
    fn an_opened_save_without_progress_or_owner_goes_on_from_the_accounts() {
        let case = Case::new("opened-empty", started(1, true, json!({}), json!({})));
        // The game was opened once with no account: a profile, and nothing earned.
        let file = case.saves().join("4D5308AB/player/1/63E83FFF");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "options").unwrap();
        // Until the player was told, it is still nobody's.
        case.told.set(false);
        case.look().unwrap();
        assert_eq!(case.owner(), Owner::Nobody);
        case.told.set(true);
        assert_eq!((case.look().unwrap().case, case.owner()), (Case_::Active, CONFIRMED));
    }

    #[test]
    fn what_only_this_save_has_waits_whatever_kind_it_is() {
        let waiting = |store: &str, id: &str, here: i64, there: i64| {
            let answer = started(1, false, json!({ store: { id: there } }), json!({}));
            let save = json!({ "table": 2, "state": "progress", "values": { store: { id: here } }, "achievements": {} });
            progress::has_more(&progress::read_output(&progress::as_printed(&save)).unwrap(), &answer)
        };
        // Bits: more of a number is not what counts.
        assert!(waiting("profile", "66", 1, 2) && !waiting("profile", "66", 2, 3) && !waiting("extras", "100", 0, 1));
        assert!(waiting("profile", "66", -2147483648, 1) && !waiting("profile", "66", -2147483648, 2147483648));
        // The lowest is the best, and 0 is none.
        assert!(waiting("persistent", "531", 5, 9) && waiting("persistent", "531", 5, 0));
        assert!(!waiting("persistent", "531", 9, 5) && !waiting("persistent", "531", 0, 5));
        assert!(waiting("persistent", "527", 9, 5) && !waiting("persistent", "527", 5, 9));
    }

    #[test]
    fn a_save_changed_during_a_request_is_not_taken_for_the_one_sent() {
        // The player restores another one while the start is on its way.
        let case = Case::with_save("changed-start", none(), "old");
        let (saves, store) = (case.saves(), Store::new(&case.root.join("app")));
        case.service.meanwhile.replace(Some(Box::new(move || store.reset(&Place { folder: saves, owner: Some(ANYA) }).unwrap())));
        assert_eq!(case.choose().unwrap_err().error, "progressChanged");
        assert_eq!(case.owner(), PROVISIONAL);
        // What was played while the account's was erased is copied before it goes too.
        let case = Case::with_save("changed-erase", others(false), "old");
        save_accounts::mark(&case.saves(), ANYA, true).unwrap();
        let file = case.saves().join(LEVEL);
        case.service.meanwhile.replace(Some(Box::new(move || fs::write(file, "played meanwhile").unwrap())));
        case.erase(&mut PendingReset::default()).unwrap();
        assert!(case.emptied());
        assert_eq!(case.backups().len(), 2);
    }

    #[test]
    fn nothing_is_touched_when_the_saves_cannot_be_held_again() {
        let case = Case::with_save("hold-lost", none(), "old");
        case.service.reach.set(Reach::CopyFindsAGame);
        assert_eq!(case.choose().unwrap_err().error, "gameRunning");
        // The start was answered, and its copy goes another time.
        assert!(case.waiting().is_some_and(|start| start.body.is_none()));
        case.service.reach.set(Reach::Whole);
        assert_eq!((case.look().unwrap().case, case.waiting()), (Case_::Active, None));
        let case = Case::with_save("hold-lost-erase", others(false), "old");
        save_accounts::mark(&case.saves(), ANYA, true).unwrap();
        let before = files_in(&case.saves());
        case.service.reach.set(Reach::FindsAGame);
        assert_eq!(case.erase(&mut PendingReset::default()).unwrap_err().error, "gameRunning");
        assert_eq!(files_in(&case.saves()), before);
    }

    #[test]
    fn the_player_is_told_once_of_each_send_the_team_takes_off() {
        let case = Case::with_save("undone", none(), "old");
        assert!(!case.choose().unwrap().corrected);
        let undone = |entries: Value| {
            let mut answer = case.service.answer();
            answer["undone"] = entries;
            case.service.progress.replace(answer);
        };
        undone(json!([{ "stream": "a", "sequence": 3, "undone": true }]));
        assert!(case.look().unwrap().corrected && case.look().unwrap().corrected, "until it was shown");
        let answer = case.service.answer();
        let shown = case.look().unwrap().taken_off;
        assert!(!case.run(|save| save.saw_correction(&answer, &shown)).unwrap().corrected);
        assert!(!case.look().unwrap().corrected);
        // Another one, and the same one once more after it counted again.
        undone(json!([{ "stream": "a", "sequence": 3, "undone": true }, { "stream": "a", "sequence": 4, "undone": true }]));
        assert!(case.look().unwrap().corrected);
        undone(json!([{ "stream": "a", "sequence": 3, "undone": false }]));
        assert!(!case.look().unwrap().corrected);
        undone(json!([{ "stream": "a", "sequence": 3, "undone": true }]));
        assert!(case.look().unwrap().corrected);
        undone(json!("soon"));
        assert!(!case.look().unwrap().corrected);
    }

    #[test]
    fn what_the_system_leaves_out_is_told_apart_from_what_the_team_takes_off() {
        let case = Case::with_save("not-counted", none(), "old");
        case.choose().unwrap();
        let undone = |entries: Value| {
            let mut answer = case.service.answer();
            answer["undone"] = entries;
            case.service.progress.replace(answer);
        };
        // Of the team, and of the system.
        let news = || {
            let look = case.look().unwrap();
            (look.corrected, look.not_counted)
        };
        let tell = || {
            let answer = case.service.answer();
            let shown = case.look().unwrap().taken_off;
            let look = case.run(|save| save.saw_correction(&answer, &shown)).unwrap();
            assert_eq!((look.corrected, look.not_counted), (false, false));
        };
        let first = json!({ "stream": "a", "sequence": 0, "undone": true, "by": "system" });
        let team = json!({ "stream": "a", "sequence": 1, "undone": true });
        let unknown = json!({ "stream": "a", "sequence": 2, "undone": true, "by": "somebody" });

        // The account's first save, told once and remembered.
        undone(json!([first]));
        assert_eq!((news(), news()), ((false, true), (false, true)), "until it was shown");
        tell();
        assert_eq!((news(), case.record().undone_told), ((false, false), vec!["a/0".to_owned()]));

        // Only what is new says which text is shown.
        undone(json!([first, team]));
        assert_eq!(news(), (true, false));
        tell();
        undone(json!([first, team, unknown]));
        assert_eq!(news(), (true, false), "an unknown one is the team's");
        tell();
        assert_eq!(news(), (false, false));

        // It counts again, and is left out once more, now with one of the team's.
        undone(json!([{ "stream": "a", "sequence": 0, "undone": false }, { "stream": "a", "sequence": 1, "undone": false }]));
        assert_eq!(news(), (false, false));
        undone(json!([first, team]));
        assert_eq!(news(), (true, true));
        tell();
        assert_eq!(news(), (false, false));
    }

    /// Puts the lists `undone` and `left_out` in the service's answer, and gives it. Null is a list it does not have.
    fn put_lists(case: &Case, undone: Value, left_out: Value) -> Value {
        let mut answer = case.service.answer();
        for (key, list) in [("undone", undone), ("left_out", left_out)] {
            if list.is_null() {
                answer.as_object_mut().unwrap().remove(key);
            } else {
                answer[key] = list;
            }
        }
        case.service.progress.replace(answer.clone());
        answer
    }

    /// One entry of `undone` by the service itself, and one of `left_out`, for the send `sequence`.
    fn taken(sequence: u64, is: bool) -> Value {
        json!({ "stream": "a", "sequence": sequence, "undone": is, "by": "system" })
    }

    fn left(sequence: u64, is: bool) -> Value {
        json!({ "stream": "a", "sequence": sequence, "left_out": is, "later": "ignored" })
    }

    /// Of the team, and of the service, as the window says it.
    fn news(case: &Case) -> (bool, bool) {
        let look = case.look().unwrap();
        assert_eq!(look.taken_off.is_empty(), !look.corrected && !look.not_counted);
        (look.corrected, look.not_counted)
    }

    /// The window is shown and closed with Continue.
    fn tell(case: &Case) {
        let (answer, shown) = (case.service.answer(), case.look().unwrap().taken_off);
        let look = case.run(|save| save.saw_correction(&answer, &shown)).unwrap();
        assert_eq!((look.corrected, look.not_counted, look.taken_off), (false, false, vec![]));
        assert_eq!(news(case), (false, false));
    }

    #[test]
    fn a_send_with_values_left_out_is_told_once_and_again_after_it_was_given_back() {
        let case = Case::with_save("left-out", none(), "old");
        case.choose().unwrap();
        // A service that does not know of them, and what cannot be understood.
        for list in [Value::Null, json!([]), json!("soon"), json!([7, { "stream": "a", "left_out": true }, { "stream": "a", "sequence": 7 }])] {
            put_lists(&case, json!([]), list);
            assert_eq!(news(&case), (false, false));
        }
        put_lists(&case, json!([]), json!([left(7, true)]));
        assert_eq!((news(&case), news(&case)), ((false, true), (false, true)), "until it was shown");
        tell(&case);
        assert_eq!((case.record().left_out_told, case.record().undone_told), (vec!["a/7".to_owned()], vec![]));
        // Only another one is news.
        put_lists(&case, json!([]), json!([left(7, true), left(8, true)]));
        assert_eq!(case.look().unwrap().taken_off, ["left_out:a/8"]);
        tell(&case);
        put_lists(&case, json!([]), json!([left(7, false), left(8, true)]));
        assert_eq!((news(&case), case.record().left_out_told), ((false, false), vec!["a/8".to_owned()]));
        put_lists(&case, json!([]), json!([left(7, true), left(8, true)]));
        assert_eq!(news(&case), (false, true));
        tell(&case);
        // An answer of a service that does not list them forgets none, not even when something else is told.
        put_lists(&case, json!([taken(1, true)]), Value::Null);
        assert_eq!(news(&case), (false, true));
        tell(&case);
        put_lists(&case, json!([taken(1, true)]), json!([left(7, true), left(8, true)]));
        assert_eq!(news(&case), (false, false));
    }

    #[test]
    fn a_send_in_both_lists_is_told_once_in_either_order() {
        // Some values first, and the whole send later.
        let case = Case::with_save("left-then-undone", none(), "old");
        case.choose().unwrap();
        put_lists(&case, json!([]), json!([left(7, true)]));
        tell(&case);
        put_lists(&case, json!([taken(7, true)]), json!([left(7, true)]));
        assert_eq!(news(&case), (false, false));
        // Its values given back, the send is still not counted, which the player knows.
        put_lists(&case, json!([taken(7, true)]), json!([left(7, false)]));
        assert_eq!((news(&case), case.record().undone_told), ((false, false), vec!["a/7".to_owned()]));

        // The whole send first. It counts again, without some values.
        let case = Case::with_save("undone-then-left", none(), "old");
        case.choose().unwrap();
        put_lists(&case, json!([taken(7, true)]), json!([]));
        tell(&case);
        put_lists(&case, json!([taken(7, true)]), json!([left(7, true)]));
        assert_eq!(news(&case), (false, false));
        put_lists(&case, json!([taken(7, false)]), json!([left(7, true)]));
        assert_eq!((news(&case), case.record().left_out_told), ((false, false), vec!["a/7".to_owned()]));

        // Both at once.
        let case = Case::with_save("undone-and-left", none(), "old");
        case.choose().unwrap();
        put_lists(&case, json!([taken(7, true)]), json!([left(7, true)]));
        let look = case.look().unwrap();
        assert_eq!((look.corrected, look.not_counted, look.taken_off), (false, true, vec!["a/7".to_owned()]));
        tell(&case);
        put_lists(&case, json!([taken(7, false)]), json!([left(7, true)]));
        assert_eq!(news(&case), (false, false));
    }

    #[test]
    fn what_the_team_takes_off_is_told_though_some_of_its_values_were_left_out() {
        let case = Case::with_save("left-then-team", none(), "old");
        case.choose().unwrap();
        let team = json!([{ "stream": "a", "sequence": 7, "undone": true }]);
        put_lists(&case, json!([]), json!([left(7, true)]));
        let shown = case.look().unwrap().taken_off;
        // The team takes it off between the window and its Continue.
        let answer = put_lists(&case, team, json!([left(7, true)]));
        let look = case.run(|save| save.saw_correction(&answer, &shown)).unwrap();
        assert_eq!((look.corrected, look.not_counted, look.taken_off), (true, false, vec!["a/7".to_owned()]));
        tell(&case);
    }

    #[test]
    fn a_whole_send_and_some_values_of_another_are_one_piece_of_news() {
        let case = Case::with_save("both-causes", none(), "old");
        case.choose().unwrap();
        put_lists(&case, json!([taken(1, true)]), json!([left(2, true)]));
        let look = case.look().unwrap();
        assert_eq!((look.corrected, look.not_counted, look.taken_off), (false, true, vec!["a/1".to_owned(), "left_out:a/2".to_owned()]));
        tell(&case);
        assert_eq!((case.record().undone_told, case.record().left_out_told), (vec!["a/1".to_owned()], vec!["a/2".to_owned()]));
    }

    #[test]
    fn what_was_taken_off_after_the_look_is_still_to_be_told() {
        let case = Case::with_save("taken-off-later", none(), "old");
        case.choose().unwrap();
        let undone = |sequences: &[u64]| {
            let mut answer = case.service.answer();
            answer["undone"] = sequences.iter().map(|sequence| json!({ "stream": "a", "sequence": sequence, "undone": true, "by": "system" })).collect();
            case.service.progress.replace(answer.clone());
            answer
        };
        undone(&[1]);
        let shown = case.look().unwrap().taken_off;
        assert_eq!(shown, ["a/1"]);
        // Another one comes between the window and its Continue.
        let answer = undone(&[1, 2]);
        let look = case.run(|save| save.saw_correction(&answer, &shown)).unwrap();
        assert_eq!((look.not_counted, look.taken_off, case.record().undone_told), (true, vec!["a/2".to_owned()], vec!["a/1".to_owned()]));
        // Once it is shown too, both are told.
        let look = case.run(|save| save.saw_correction(&answer, &["a/2".to_owned()])).unwrap();
        assert_eq!((look.not_counted, look.taken_off, case.record().undone_told), (false, vec![], vec!["a/1".to_owned(), "a/2".to_owned()]));
    }

    #[test]
    fn a_first_save_that_is_not_counted_is_told_and_sent_only_once() {
        let case = Case::with_save("start-not-counted", none(), "old");
        // The service keeps the start without its experience, and says so in its answer.
        case.service.leaves_out.set(true);
        let look = case.choose().unwrap();
        assert_eq!((look.case, look.not_counted, look.sending), (Case_::Active, true, Some(Sending::Saved)));
        let (sent, files) = (case.service.sent(), case.files());
        for _ in 0..3 {
            let look = case.look().unwrap();
            assert_eq!((look.case, look.not_counted, look.sending), (Case_::Active, true, Some(Sending::Saved)));
        }
        assert_eq!((case.service.sent(), case.files(), case.waiting()), (sent, files, None));
    }

    #[test]
    fn what_is_not_counted_is_not_said_to_wait_and_what_waits_still_is() {
        let case = Case::with_save("waits-or-not", none(), "old");
        case.choose().unwrap();
        let xp = case.service.answer()["values"]["persistent"]["527"].clone();
        let started_at = case.record().started_at.unwrap();
        let put = |file: &str, json: Value| save_files::write_kept(&case.saves().join("azura-save").join(file), &json);
        let sends = |counted: u64| {
            put("agreed.json", json!({ "format": 1, "started_at": started_at, "counted": counted, "values": { "persistent": { "527": xp } }, "achievements": { "5": 0 } }));
        };
        put(&format!("sends/{started_at}/state.json"), json!({ "format": 1, "stream": "s", "streams": { "s": { "last": 1, "top": 1 } } }));
        put(&format!("sends/{started_at}/1.json"), json!({ "format": 1, "stream": "s", "sequence": 1, "payments": [{ "id": "p1", "normal": 5, "event": 0 }] }));
        put(&format!("sends/{started_at}/2.json"), json!({ "format": 1, "payments": [{ "id": "p2", "normal": 5, "event": 0 }] }));
        let answer = |undone: bool| {
            let mut answer = case.service.answer();
            answer["values"]["persistent"]["527"] = json!(0);
            answer["undone"] = json!([{ "stream": "s", "sequence": 1, "undone": undone, "by": "system" }]);
            case.service.progress.replace(answer);
        };
        // Only what is not counted, both, and only what waits.
        answer(true);
        sends(1);
        assert_eq!(case.look().unwrap().sending, Some(Sending::Saved));
        sends(2);
        assert_eq!(case.look().unwrap().sending, Some(Sending::Waiting));
        answer(false);
        assert_eq!(case.look().unwrap().sending, Some(Sending::Waiting));
        // The same with a send that counts without some of its values, until the team gives them back.
        for (left_out, counted, sending) in [(true, 1, Sending::Saved), (true, 2, Sending::Waiting), (false, 1, Sending::Waiting)] {
            put_lists(&case, json!([]), json!([{ "stream": "s", "sequence": 1, "left_out": left_out }]));
            sends(counted);
            assert_eq!(case.look().unwrap().sending, Some(sending), "{left_out} {counted}");
        }
        // Without the sends it is not known, and nothing is said.
        answer(true);
        fs::remove_file(case.saves().join(format!("azura-save/sends/{started_at}/state.json"))).unwrap();
        assert_eq!(case.look().unwrap().sending, None);
    }

    #[test]
    fn a_record_with_only_names_of_sends_still_says_what_was_told() {
        let case = Case::new("told-before", started(3, false, json!({}), json!({})));
        case.play("", "old");
        let file = case.saves().join("azura-save/save.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            "format = 1\naccount = 42\nownership = \"confirmed\"\nmade_at = 5\ngeneration = 3\nstarted_at = 3000000\n\
             seen_generation = 3\nseen_started_at = 3000000\nseen_revision = 1\nundone_told = [\"a/3\"]\n",
        )
        .unwrap();
        let mut answer = case.service.answer();
        answer["undone"] = json!([{ "stream": "a", "sequence": 3, "undone": true }]);
        case.service.progress.replace(answer.clone());
        let look = case.look().unwrap();
        assert_eq!((look.case, look.corrected, look.not_counted), (Case_::Active, false, false));
        answer["undone"] = json!([{ "stream": "a", "sequence": 3, "undone": true }, { "stream": "a", "sequence": 4, "undone": true, "by": "system" }]);
        case.service.progress.replace(answer);
        let look = case.look().unwrap();
        assert_eq!((look.corrected, look.not_counted), (false, true));
        // Of the send it was told of, values left out are not news, and those of another are.
        put_lists(&case, json!([taken(3, true)]), json!([left(3, true)]));
        assert_eq!(news(&case), (false, false));
        put_lists(&case, json!([taken(3, true)]), json!([left(3, true), left(5, true)]));
        assert_eq!(news(&case), (false, true));
        tell(&case);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("undone_told = [\"a/3\"]\n") && text.contains("left_out_told = [\"a/3\", \"a/5\"]\n"), "{text}");
    }

    #[test]
    fn a_save_can_be_left_for_another_account_until_it_is_sent() {
        const BAIRD: u64 = 77;
        let case = Case::with_save("leave", none(), "old");
        let before = case.files();
        assert!(case.look().unwrap().can_leave);
        let answer = none();
        let look = case.run(|save| save.leave(&answer)).unwrap();
        // This account starts anew, and the save waits as it was for the one that signs in next.
        assert_eq!((look.case, look.started_empty, case.owner(), case.files()), (Case_::Active, true, Owner::Nobody, before.clone()));
        // The player left it on purpose: it can be played, and is not told as news.
        assert_eq!(look.other.map(|other| other.told), Some(true));
        case.service.progress.replace(none());
        let look = case.run_as(BAIRD, |save| save.look(&answer)).unwrap();
        assert_eq!((look.case, case.owner()), (Case_::Choose, Owner::Account { id: BAIRD, confirmed: false }));
        assert_eq!(case.files(), before);
        // Not while its start may have arrived, nor afterwards.
        let case = Case::with_save("leave-late", none(), "old");
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        assert!(case.run(|save| save.leave(&answer)).is_err());
        case.service.reach.set(Reach::Whole);
        assert!(!case.look().unwrap().can_leave);
        let answer = case.service.answer();
        assert!(case.run(|save| save.leave(&answer)).is_err());
        assert_eq!(case.owner(), CONFIRMED);
    }

    #[test]
    fn two_accounts_on_one_computer_never_touch_each_others_save() {
        const BAIRD: u64 = 77;
        let case = Case::with_save("two-accounts", none(), "old");
        case.choose().unwrap();
        let (anya, before) = (case.service.answer(), files_in(&case.saves()));
        // The service holds the other account's progress from here on.
        case.service.progress.replace(none());
        case.service.start.replace(None);
        let look = case.run_as(BAIRD, |save| save.look(&none())).unwrap();
        assert!(look.started_empty);
        case.play("players/2", "bairds");
        let answer = case.service.answer();
        case.run_as(BAIRD, |save| save.erase(&answer, &mut PendingReset::default())).unwrap();
        let first: Vec<_> = files_in(&case.saves()).into_iter().filter(|(path, _)| !path.starts_with("players/")).collect();
        assert_eq!(first, before);
        assert_eq!(case.run(|save| save.look(&anya)).unwrap().case, Case_::Active);
        // Anya's account is deleted: its save stays, and nobody is given it.
        save_accounts::leave(&case.saves(), ANYA).unwrap();
        assert_eq!(case.owner(), Owner::Left);
        case.run_as(5, |save| save.look(&none())).unwrap();
        case.run(|save| save.look(&none())).unwrap();
        let kept: Vec<_> = before.iter().filter(|(path, _)| !path.starts_with("azura-save/")).cloned().collect();
        let now: Vec<_> = case.files().into_iter().filter(|(path, _)| !path.starts_with("players/")).collect();
        assert_eq!((case.owner(), now), (Owner::Left, kept));
    }

    #[test]
    fn a_save_that_a_game_holds_is_not_replaced_nor_its_account_erased() {
        let case = Case::with_save("held", others(false), "old");
        save_accounts::mark(&case.saves(), ANYA, false).unwrap();
        let path = case.saves().join("azura-save/in-use.lock");
        let game = fs::File::create(&path).unwrap();
        game.lock().unwrap();
        let before = case.files();
        assert_eq!(case.join().unwrap_err().error, "gameRunning");
        assert_eq!(case.erase(&mut PendingReset::default()).unwrap_err().error, "gameRunning");
        assert_eq!((case.files(), case.service.sent()), (before, 0));
        // The file alone means nothing, and it stays.
        drop(game);
        assert_eq!(case.join().unwrap().case, Case_::Active);
        assert!(path.is_file());
    }

    /// `progress::Case`, whose name this module's own `Case` takes.
    use crate::progress::Case as Case_;

    /// The client against a real service on this computer, with an account made for it. Run it by hand, with
    /// alboria-server's `npm run local` and `ALBORIA_API_URL` set to its address:
    /// `cargo test -- --ignored a_real_local_service`. With `ALBORIA_AZURA_DEV_BUILDS=0` in both, the
    /// service refuses development builds, as the public one does.
    #[test]
    #[ignore = "needs a local alboria-server"]
    fn a_real_local_service_takes_what_the_launcher_sends() {
        use crate::alboria::{Alboria, load_or_create_identity};
        use tauri::async_runtime::block_on;

        let address = std::env::var("ALBORIA_API_URL").unwrap_or_default();
        assert!(address.starts_with("http://127.0.0.1:"), "only a service on this computer: {address}");
        let takes_dev_builds = std::env::var("ALBORIA_AZURA_DEV_BUILDS").as_deref() != Ok("0");

        // The texts that are published, as the notice of them needs them.
        let service = Alboria::default();
        let texts = block_on(service.texts()).unwrap();
        println!("texts: {texts:?}");
        assert_eq!(texts.iter().map(|text| text.document).collect::<Vec<_>>(), crate::legal_texts::Document::ALL);

        let case = Case::with_save("live", none(), "old");
        let alboria = Alboria::default();
        let identity = load_or_create_identity(&case.root.join("identity")).unwrap();
        let (gamertag, email) = ("Anya Test", format!("anya-{}@example.test", std::process::id()));
        let sent = block_on(alboria.request_code(&identity, "create", &email, Some(gamertag), "en")).unwrap();
        let session = block_on(alboria.verify(&identity, "create", &email, sent.dev_code.as_deref(), Some(gamertag), "en")).unwrap();
        let account = session.account_id.expect("the service sends the account's id");

        let log = RefCell::new(Vec::new());
        let ask = |route: &str, body: Option<&Value>| {
            let answer = block_on(alboria.request_of(account, &identity, gamertag, route, body));
            let said = match &answer {
                Ok(answer) => format!("200 {answer}"),
                Err(error) => format!("{} {} {}", error.status, error.error, error.message),
            };
            let game = body.map(|body| body["game"].to_string()).unwrap_or_default();
            println!("{route} game={game} -> {}", said.chars().take(420).collect::<String>());
            log.borrow_mut().push(route.to_owned());
            answer
        };
        let now = || ask(progress::ROUTE, None).unwrap();
        let send = |route: &str, body: &Value| ask(route, Some(body));
        let saves = case.saves();
        let as_build = |game: &str, work: &dyn Fn(&AccountSave) -> Result<Look, AlboriaError>| {
            work(&AccountSave { root: &saves, account, gamertag, told: true, game, backups: &case.store, read: &read, send: &send })
        };
        let kept = || save_accounts::start_of(&saves, account).unwrap();
        let refused = |answer: Result<Value, AlboriaError>| {
            let error = answer.unwrap_err();
            (error.status, error.error)
        };
        let before = case.files();

        // A new account has nothing, and the player is asked.
        assert_eq!(progress::standing_in(&now()), Some(Standing::NotStarted));
        assert_eq!(as_build("0.8.2", &|save| save.look(&now())).unwrap().case, Case_::Choose);

        // Without the build, or with one that is not a version, nothing is taken.
        let body = json!({ "request": "live-request-1", "stream": "live-stream-1", "table": 2, "empty": true });
        let with = |body: &Value, game: Value| {
            let mut body = body.clone();
            body["game"] = game;
            body
        };
        for (route, body) in [
            (progress::START_ROUTE, body.clone()),
            (progress::COPY_ROUTE, json!({ "generation": 1, "started_at": 1, "files": { "PlayerStorage.dat": "AAAA" } })),
            (progress::RESET_ROUTE, json!({ "request": "live-request-2", "generation": 1, "started_at": 1 })),
        ] {
            assert_eq!(refused(send(route, &body)), (400, "bad_request".into()), "{route}");
            assert_eq!(refused(send(route, &with(&body, json!("0.8.2 dev")))), (400, "bad_request".into()), "{route}");
            if !takes_dev_builds {
                assert_eq!(refused(send(route, &with(&body, json!("0.8.2-dev")))), (403, "dev_build".into()), "{route}");
            }
        }
        assert_eq!(progress::standing_in(&now()), Some(Standing::NotStarted));

        // The save the player chooses, from a development build.
        let chosen = as_build("0.8.2-dev", &|save| save.choose(&now()));
        if takes_dev_builds {
            assert_eq!(chosen.unwrap().case, Case_::Active);
        } else {
            assert_eq!(chosen.unwrap_err().error, "dev_build");
            assert_eq!((progress::standing_in(&now()), case.files()), (Some(Standing::NotStarted), before.clone()));
            // It is kept, and nothing goes out by itself again.
            let start = kept().unwrap();
            let asked = log.borrow().len();
            assert_eq!(as_build("0.8.2-dev", &|save| save.look(&none())).unwrap().case, Case_::Choose);
            assert_eq!((log.borrow().len(), kept().as_ref()), (asked, Some(&start)));
            // The very same start is taken with the name of a release, and again with another one.
            let body = start.body.unwrap();
            let answer = send(progress::START_ROUTE, &with(&body, json!("0.8.2"))).unwrap();
            assert_eq!(send(progress::START_ROUTE, &with(&body, json!("0.8.3"))).unwrap(), answer);
            assert_eq!(answer["generation"], 1);
            // This save is not known as the account's here, so it goes back to nothing by a reset.
            let reset = json!({ "request": "live-request-3", "generation": 1, "started_at": answer["started_at"], "game": "0.8.2" });
            assert_eq!(send(progress::RESET_ROUTE, &reset).unwrap()["generation"], 2);
            return;
        }
        // The first copy went after the start, and the account has what the save holds.
        assert_eq!((kept(), case.files()), (None, before));
        let answer = now();
        assert!(matches!(progress::standing_in(&answer), Some(Standing::Started { empty_start: false })));
        let look = as_build("0.8.2", &|save| save.look(&answer)).unwrap();
        println!("look: {look:?}");
        assert_eq!((look.case, look.sending, !look.account.unwrap().started_on.is_empty()), (Case_::Active, Some(Sending::Saved), true));

        // The reset empties both, and the launcher follows the new generation.
        let pending = RefCell::new(PendingReset::default());
        let look = as_build("0.8.2-test.3", &|save| save.erase(&answer, &mut pending.borrow_mut())).unwrap();
        assert_eq!((look.case, case.emptied()), (Case_::Active, true));
        let (record, moment) = (save_accounts::record_of(&saves), progress::moment_in(&now()).unwrap());
        assert_eq!((record.generation, record.started_at), (Some(moment.generation), Some(moment.started_at)));
        // The same reset sent again gives the same.
        let erase = |request: &str, state: &Value| {
            let body = json!({ "request": request, "generation": state["generation"], "started_at": state["started_at"], "game": "0.8.2" });
            send(progress::RESET_ROUTE, &body)
        };
        let second = now();
        let third = erase("live-request-4", &second).unwrap();
        assert_eq!((third["generation"].clone(), erase("live-request-4", &second).unwrap()), (json!(3), third.clone()));
        // It does not erase what it made, and one of an earlier generation, or with another start, erases nothing.
        assert_eq!(refused(erase("live-request-4", &third)), (409, "request_reused".into()));
        let error = erase("live-request-5", &second).unwrap_err();
        assert_eq!((error.status, error.error.as_str()), (409, "progress_reset"));
        // The refusal says how the account is now, by which a reset done long ago is known.
        assert_eq!(progress::moment_in(&error.progress.unwrap()), progress::moment_in(&third));
        let copy = |state: &Value| {
            let files = json!({ "PlayerStorage.dat": "AAAA" });
            send(progress::COPY_ROUTE, &json!({ "generation": state["generation"], "started_at": state["started_at"], "files": files, "game": "0.8.2" }))
        };
        assert!(copy(&third).is_ok() && copy(&third).is_ok());
        let other = born(1, third.clone());
        assert_eq!((refused(copy(&other)), refused(erase("live-request-6", &other))), ((409, "progress_reset".into()), (409, "progress_reset".into())));
        let mut undated = third.clone();
        undated["started_at"] = Value::Null;
        assert_eq!((refused(copy(&undated)), refused(erase("live-request-7", &undated))), ((400, "bad_request".into()), (400, "bad_request".into())));
        assert_eq!(progress::moment_in(&now()), progress::moment_in(&third));
    }

    #[test]
    fn a_start_carries_the_records_of_this_computer_and_goes_again_with_the_same() {
        let file = |wave: u64| json!({ "format": 1, "for": "", "best": { "horde": { "mp_map": { "casual": { "wave": wave, "score": 7 } } }, "beast": {} }, "waiting": [], "match": null });
        let records = json!([{ "mode": "horde", "map": "mp_map", "difficulty": "casual", "wave": 5, "score": 7 }]);
        let base = |case: &Case| -> Value { serde_json::from_slice(&fs::read(case.saves().join(save_accounts::BASE_FILE)).unwrap()).unwrap() };
        let case = Case::with_save("records-start", none(), "old");
        wave_records::write_for_tests(&case.saves(), &file(5));
        case.service.reach.set(Reach::Lost);
        assert!(case.choose().is_err());
        assert_eq!(base(&case)["records"], records);
        // What is played or damaged meanwhile changes nothing of it.
        wave_records::write_for_tests(&case.saves(), &file(9));
        case.service.reach.set(Reach::AnswerLost);
        assert!(case.look().is_err() || case.waiting().is_some());
        fs::write(case.saves().join("azura-save/records.json"), "damaged").unwrap();
        case.service.reach.set(Reach::Whole);
        assert_eq!(case.look().unwrap().case, Case_::Active);
        let bodies = case.service.bodies(progress::START_ROUTE);
        assert!(bodies.len() > 1 && bodies.iter().all(|body| body.to_string() == bodies[0].to_string()), "{bodies:?}");
        assert_eq!((&bodies[0]["records"], &base(&case)["records"]), (&records, &records));
    }

    #[test]
    fn a_start_goes_without_records_when_there_are_none_to_read_and_a_join_sends_nothing() {
        for damaged in [false, true] {
            let case = Case::with_save("records-without", none(), "old");
            if damaged {
                fs::create_dir_all(case.saves().join("azura-save")).unwrap();
                fs::write(case.saves().join("azura-save/records.json"), "damaged").unwrap();
            }
            assert_eq!(case.choose().unwrap().case, Case_::Active);
            assert!(case.service.bodies(progress::START_ROUTE)[0].get("records").is_none());
            let base = fs::read_to_string(case.saves().join(save_accounts::BASE_FILE)).unwrap();
            assert!(base.contains("\"records\":[]"), "{base}");
        }
        let case = Case::with_save("records-join", others(false), "old");
        save_accounts::mark(&case.saves(), ANYA, false).unwrap();
        case.join().unwrap();
        assert_eq!(case.service.sent(), 0);
    }

    #[test]
    fn a_save_with_records_alone_does_not_start_from_nothing() {
        let file = |wave: u64| json!({ "format": 1, "for": "", "best": { "horde": { "mp_map": { "casual": { "wave": wave, "score": 0 } } }, "beast": {} }, "waiting": [], "match": null });
        // A record of nothing is none for the service.
        for (wave, empty) in [(3, false), (0, true)] {
            let case = Case::new("records-alone", none());
            wave_records::write_for_tests(&case.saves(), &file(wave));
            assert_eq!(case.look().unwrap().case, Case_::Active);
            let body = &case.service.bodies(progress::START_ROUTE)[0];
            assert_eq!((&body["empty"], body.get("records").is_some()), (&json!(empty), !empty), "{body}");
            let base: Value = serde_json::from_slice(&fs::read(case.saves().join(save_accounts::BASE_FILE)).unwrap()).unwrap();
            assert_eq!(base["records"].as_array().unwrap().len(), usize::from(!empty));
            assert_eq!((case.owner(), case.waiting()), (CONFIRMED, None));
        }
        // Another computer started from nothing before this start arrived: the save goes on from that one.
        let case = Case::new("records-alone-late", none());
        wave_records::write_for_tests(&case.saves(), &file(3));
        case.service.reach.set(Reach::Lost);
        assert!(case.look().is_err() && case.waiting().is_some());
        case.service.reach.set(Reach::Whole);
        case.service.progress.replace(started(1, true, json!({}), json!({})));
        assert_eq!((case.look().unwrap().case, case.owner(), case.waiting()), (Case_::Active, CONFIRMED, None));
    }

    #[test]
    fn erasing_removes_what_was_played_after_a_copy_and_joining_does_not() {
        const PLAYED: [&str; 3] = ["azura-save/sends/1000/1.json", "azura-save/kept-progress/1-1/store", "azura-save/records.json"];
        const ABOUT: [&str; 2] = ["azura-save/agreed.json", "azura-save/answered.json"];
        let fill = |case: &Case| {
            for path in PLAYED.into_iter().chain(ABOUT) {
                let file = case.saves().join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, path).unwrap();
            }
        };
        let there = |case: &Case, paths: &[&str]| paths.iter().filter(|path| case.is_file(path)).count();
        let case = Case::with_save("join-played", others(false), "old");
        save_accounts::mark(&case.saves(), ANYA, false).unwrap();
        fill(&case);
        case.join().unwrap();
        assert_eq!((there(&case, &PLAYED), there(&case, &ABOUT)), (3, 0));
        // The service does not answer: nothing goes. Then all of it does.
        fill(&case);
        let mut pending = PendingReset::default();
        case.service.reach.set(Reach::Lost);
        assert!(case.erase(&mut pending).is_err());
        assert_eq!((there(&case, &PLAYED), there(&case, &ABOUT)), (3, 2));
        case.service.reach.set(Reach::Whole);
        case.erase(&mut pending).unwrap();
        assert_eq!((there(&case, &PLAYED), there(&case, &ABOUT)), (0, 0));
        let copies = files_in(&case.root.join("app"));
        for path in PLAYED {
            assert!(copies.iter().any(|(copy, text)| copy.ends_with(&format!("/played/{path}")) && text == path), "{path}: {copies:?}");
        }
    }
}
