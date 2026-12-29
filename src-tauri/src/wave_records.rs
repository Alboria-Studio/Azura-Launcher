//! The records of Horde and Beast that this computer holds, as the start of the account's progress
//! carries them.
//!
//! The runtime keeps them in the save's `azura-save/records.json`: the SHA-256 of the rest on the first
//! line, and then one line of JSON with
//! - `for`: which progress they are of, empty when they were made with no account;
//! - `best`: the best of each map and difficulty;
//! - `waiting`: the matches that the account may not have yet;
//! - `match`: the one that was in play.
//!
//! The start carries `best`, and only when it is the save's own: made with no account, or marked with a name
//! that the caller knows for it (`AccountSave::records`). It goes whole and as it is: the runtime compares it
//! with the file, and takes the records for another progress's when they are not the same. The other two never
//! go: the runtime sends them itself, and they would count twice.
//!
//! Nothing in the file may stop a start: one that cannot be read, or that holds anything the service would
//! refuse, gives no records.

use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::save_files;

const FILE: &str = save_files::RECORDS;
const FORMAT: u64 = 1;
/// The most that a start carries.
const MOST: usize = 200;
const NAME_MAX: usize = 64;
/// The largest number that the service reads exactly.
const LARGEST: u64 = (1 << 53) - 1;
const MODES: [&str; 2] = ["horde", "beast"];

/// The records for the start of the account's progress from the save `save`, one for each mode, map and
/// difficulty: those made with no account, or marked with one of `own`. Empty when there is none to send.
pub fn for_start(save: &Path, own: &[String]) -> Vec<Value> {
    let bytes = match fs::read(save_files::within(save, FILE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            log::warn!("The records of Horde and Beast cannot be read, and the start goes without them: {error}");
            return Vec::new();
        }
    };
    let Some(mut records) = records_in(&bytes, own) else {
        log::warn!("The file with the records of Horde and Beast is not whole, and the start goes without them");
        return Vec::new();
    };
    if records.len() > MOST {
        log::warn!("Of {} records of Horde and Beast, the start carries {MOST}", records.len());
        records.truncate(MOST);
    }
    records
}

/// Whether `records` are progress for the service, which takes no start with only zeros but an empty one.
pub fn hold_something(records: &[Value]) -> bool {
    let above_zero = |value: &Value| value.as_u64().is_some_and(|value| value > 0);
    records.iter().any(|record| ["wave", "score", "time_ms"].iter().any(|key| above_zero(&record[*key])))
}

/// The records of the file that a start carries; `None` when it is not whole or not of this format.
fn records_in(bytes: &[u8], own: &[String]) -> Option<Vec<Value>> {
    let file = save_files::kept_json(bytes)?;
    if file["format"] != FORMAT {
        return None;
    }
    let whose = file["for"].as_str()?;
    if !whose.is_empty() && !own.iter().any(|own| own == whose) {
        return Some(Vec::new());
    }
    let mut records = Vec::new();
    for mode in MODES {
        for (map, difficulties) in file["best"][mode].as_object()? {
            for (difficulty, figures) in difficulties.as_object()? {
                records.push(record(mode, map, difficulty, figures.as_object()?)?);
            }
        }
    }
    Some(records)
}

/// One record as the service takes it, and `None` when it would refuse it.
fn record(mode: &str, map: &str, difficulty: &str, figures: &Map<String, Value>) -> Option<Value> {
    let whole = |key: &str, least: u64| figures.get(key)?.as_u64().filter(|value| (least..=LARGEST).contains(value));
    if !is_name(map) || !is_name(difficulty) {
        return None;
    }
    let mut record = json!({ "mode": mode, "map": map, "difficulty": difficulty, "wave": whole("wave", 0)? });
    if mode == "horde" {
        record["score"] = json!(whole("score", 0)?);
    } else if figures.get("time_ms").is_some_and(|time| !time.is_null()) {
        record["time_ms"] = json!(whole("time_ms", 1)?);
    }
    Some(record)
}

/// Whether the service takes `name` for a map or a difficulty: 1 to 64 lower-case letters, digits, `_`, `-`
/// and `.`, the first one a letter.
fn is_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.');
    name.len() <= NAME_MAX && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(allowed)
}

/// Writes `file` in the save `save` as the runtime does.
#[cfg(test)]
pub fn write_for_tests(save: &Path, file: &Value) {
    save_files::write_kept(&save_files::within(save, FILE), file);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempFolder;

    fn file(whose: &str, best: Value) -> Value {
        json!({ "format": 1, "for": whose, "best": best, "waiting": [], "match": null })
    }

    fn sent(name: &str, file: &Value) -> Vec<Value> {
        let save = TempFolder::new(name);
        write_for_tests(&save, file);
        for_start(&save, &[])
    }

    fn some_bests() -> Value {
        json!({
            "horde": { "mp_rustlung": { "difficultysettings_casual": { "wave": 23, "score": 48210 } } },
            "beast": { "mp_rustlung": {
                "difficultysettings_casual": { "wave": 12, "time_ms": 1834000 },
                "difficultysettings_normal": { "wave": 5 },
                "difficultysettings_insane": { "wave": 2, "time_ms": null },
            } },
        })
    }

    #[test]
    fn a_start_carries_the_best_of_each_map_and_difficulty() {
        let expected = json!([
            { "mode": "horde", "map": "mp_rustlung", "difficulty": "difficultysettings_casual", "wave": 23, "score": 48210 },
            { "mode": "beast", "map": "mp_rustlung", "difficulty": "difficultysettings_casual", "wave": 12, "time_ms": 1834000 },
            { "mode": "beast", "map": "mp_rustlung", "difficulty": "difficultysettings_insane", "wave": 2 },
            { "mode": "beast", "map": "mp_rustlung", "difficulty": "difficultysettings_normal", "wave": 5 },
        ]);
        assert_eq!(json!(sent("records", &file("", some_bests()))), expected);
    }

    #[test]
    fn with_no_records_nothing_is_said() {
        assert!(for_start(&TempFolder::new("records-none"), &[]).is_empty());
        assert!(sent("records-empty", &file("", json!({ "horde": {}, "beast": {} }))).is_empty());
    }

    #[test]
    fn a_start_carries_no_more_than_the_service_takes() {
        let maps = |count: usize| -> Value { (0..count).map(|n| (format!("map{n:03}"), json!({ "casual": { "wave": n, "score": n } }))).collect::<Map<_, _>>().into() };
        for (count, expected) in [(200, 200), (201, 200), (350, 200)] {
            let records = sent("records-many", &file("", json!({ "horde": maps(count), "beast": {} })));
            assert_eq!(records.len(), expected);
        }
    }

    #[test]
    fn a_file_that_is_not_whole_gives_no_records() {
        let save = TempFolder::new("records-damaged");
        write_for_tests(&save, &file("", some_bests()));
        let path = save_files::within(&save, FILE);
        let whole = fs::read(&path).unwrap();
        for bytes in [Vec::new(), b"{}".to_vec(), whole[..whole.len() - 1].to_vec(), String::from_utf8(whole).unwrap().replace("48210", "48211").into_bytes()] {
            fs::write(&path, bytes).unwrap();
            assert!(for_start(&save, &[]).is_empty());
        }
        // Nor does a folder in its place stop anything.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(for_start(&save, &[]).is_empty());
    }

    #[test]
    fn what_the_service_would_refuse_gives_no_records() {
        let mut newer = file("", some_bests());
        newer["format"] = json!(2);
        assert!(sent("records-newer", &newer).is_empty());
        let horde = |map: &str, figures: Value| file("", json!({ "horde": { map: { "casual": figures } }, "beast": {} }));
        let beast = |figures: Value| file("", json!({ "horde": {}, "beast": { "map": { "casual": figures } } }));
        let long = "m".repeat(65);
        let refused = [
            horde("1map", json!({ "wave": 1, "score": 1 })),
            horde("Map", json!({ "wave": 1, "score": 1 })),
            horde("ma p", json!({ "wave": 1, "score": 1 })),
            horde(&long, json!({ "wave": 1, "score": 1 })),
            horde("", json!({ "wave": 1, "score": 1 })),
            horde("map", json!({ "wave": 1 })),
            horde("map", json!({ "wave": -1, "score": 1 })),
            horde("map", json!({ "wave": 1.5, "score": 1 })),
            horde("map", json!({ "wave": 1, "score": LARGEST + 1 })),
            beast(json!({ "wave": 1, "time_ms": 0 })),
            beast(json!({ "wave": 1, "time_ms": "1" })),
            beast(json!({ "time_ms": 1 })),
            file("", json!({ "horde": {} })),
            file("", json!([])),
        ];
        for file in refused {
            assert!(sent("records-refused", &file).is_empty(), "{file}");
        }
    }

    #[test]
    fn only_the_best_made_with_no_account_goes() {
        let entry = json!({ "id": "i", "mode": "horde", "map": "other", "difficulty": "casual", "wave": 30, "score": 9 });
        let mut file = file("", json!({ "horde": { "a": { "casual": { "wave": 0, "score": 0 } } }, "beast": {} }));
        file["waiting"] = json!([entry]);
        file["match"] = entry;
        // One of no wave is a record too, though a start of nothing else is an empty one.
        let expected = [json!({ "mode": "horde", "map": "a", "difficulty": "casual", "wave": 0, "score": 0 })];
        assert_eq!(sent("records-best", &file), expected);
        assert!(!hold_something(&expected) && !hold_something(&[]));
        // Marked, they go only with a mark of the save's own.
        let save = TempFolder::new("records-whose");
        let own = ["1766491200000".to_owned(), "a-stream".to_owned()];
        for (whose, goes) in [("", true), ("1766491200000", true), ("a-stream", true), ("1766491200001", false), ("another", false)] {
            file["for"] = json!(whose);
            write_for_tests(&save, &file);
            assert_eq!(for_start(&save, &own), if goes { expected.to_vec() } else { Vec::new() }, "{whose}");
        }
        file["for"] = Value::Null;
        write_for_tests(&save, &file);
        assert!(for_start(&save, &own).is_empty());
        for (figures, holds) in [(json!({ "wave": 1, "score": 0 }), true), (json!({ "wave": 0, "score": 1 }), true), (json!({ "wave": 0, "time_ms": 1 }), true), (json!({ "wave": 0 }), false)] {
            assert_eq!(hold_something(&[figures]), holds);
        }
    }
}
