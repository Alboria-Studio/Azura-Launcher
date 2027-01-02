//! Whether something that a save earned still waits to be sent to its account.
//!
//! A save can have more than the account for two reasons: what it has is still to be sent, or it was sent
//! and the account does not count it, whole (`undone` in the service's answer) or some of its values
//! (`left_out`). The values do not tell one from
//! the other. What the runtime keeps in `azura-save` does, and it is only read here:
//!
//! - `sends/<started_at>/<n>.json`, and `<n>.copy`, the same again: each send, with its `stream` and
//!   `sequence` once it was about to go.
//! - `sends/<started_at>/state.json`: the last number that the service has of each stream.
//! - `sends/payments.json`: the experience that is in no send yet.
//! - `agreed.json`: the values up to which everything is in a send or in the account (the base), and how
//!   many sends it counts.
//!
//! Each has the SHA-256 of the rest on its first line. Before the game first opens the save after its start
//! there is none of them, and `started.json` has what the start sent.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::progress::{self, SaveRead};
use crate::save_accounts;
use crate::save_files;

const FORMAT: u64 = 1;

/// A file of the runtime's, as it is on the disk.
enum Kept {
    Missing,
    /// It cannot be read, is not whole or is of another version.
    Unclear,
    Whole(Value),
}

fn kept(path: &Path) -> Kept {
    match fs::read(path) {
        Ok(bytes) => save_files::kept_json(&bytes).filter(|json| json["format"] == FORMAT).map_or(Kept::Unclear, Kept::Whole),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Kept::Missing,
        Err(_) => Kept::Unclear,
    }
}

/// Whether something of the save `folder`, which holds `read`, waits to be sent, by the service's `answer`
/// to who asked with the stream of the save (`save_accounts::stream_of`). `None` when it is not certain.
pub fn something_waits(folder: &Path, read: &SaveRead, answer: &Value) -> Option<bool> {
    let started_at = progress::moment_in(answer)?.started_at;
    if save_accounts::record_of(folder).started_at != Some(started_at) {
        return None;
    }
    let base = match kept(&save_files::within(folder, "azura-save/agreed.json")) {
        Kept::Whole(base) if base["started_at"] == started_at => base,
        Kept::Unclear => return None,
        // The game has not opened the save since its start.
        Kept::Missing | Kept::Whole(_) => {
            let started = fs::read(save_files::within(folder, save_accounts::BASE_FILE)).ok()?;
            let started = serde_json::from_slice::<Value>(&started).ok()?;
            return (!progress::has_more(read, &started)).then_some(false);
        }
    };
    let Kept::Whole(state) = kept(&save_files::within(folder, &format!("azura-save/sends/{started_at}/state.json"))) else {
        return None;
    };
    let undone = progress::undone_in(answer, true);
    // The service has every send that it names, whatever it counts of it.
    let arrived = [undone.clone(), progress::left_out_in(answer, true)].concat();
    let counted = base["counted"].as_u64()?;
    let mut certain = base["held_back"] != true;
    let mut paid = HashSet::new();
    // The sends of which the service did not know some value, and those whose such values went in another.
    let (mut partial, mut again) = (Vec::new(), HashSet::new());
    let mut waits = false;
    for number in 1..=counted {
        let file = |ending: &str| kept(&save_files::within(folder, &format!("azura-save/sends/{started_at}/{number}.{ending}")));
        let ((Kept::Whole(send), _) | (_, Kept::Whole(send))) = (file("json"), file("copy")) else {
            certain = false;
            continue;
        };
        paid.extend(payments(&send).filter_map(|payment| payment["id"].as_str().map(str::to_owned)));
        again.extend(send["again"].as_array().into_iter().flatten().filter_map(Value::as_u64));
        // Of a send taken off nothing goes again. One that counts without some values is as any other here.
        if left_some(&send) && !name_of(&send).is_some_and(|name| undone.contains(&name)) {
            partial.push(number);
        }
        if holds_nothing(&send) {
            continue;
        }
        match is_sent(&send, &state, &arrived, answer) {
            Some(sent) => waits |= !sent,
            None => certain = false,
        }
    }
    match kept(&save_files::within(folder, "azura-save/sends/payments.json")) {
        Kept::Whole(notes) => {
            // Those of another progress are not this one's, and those in a send are only still to be cleaned.
            let own = notes["for"].as_str() == Some(started_at.to_string().as_str());
            let amount = |payment: &Value, of: &str| payment[of].as_i64().unwrap_or(0);
            waits |= own
                && payments(&notes).any(|payment| {
                    amount(payment, "normal") + amount(payment, "event") > 0 && !payment["id"].as_str().is_some_and(|id| paid.contains(id))
                });
        }
        Kept::Missing => {}
        Kept::Unclear => certain = false,
    }
    if waits {
        return Some(true);
    }
    // Those values only go again with another version of the game, so they neither are sent nor surely will be.
    certain &= partial.iter().all(|number| again.contains(number));
    // What the save has beyond the base, or beyond what it had when the account's came lower, is in no send.
    let known = !progress::has_more(read, &base) || base.get("save").is_some_and(|had| !progress::has_more(read, had));
    (certain && known).then_some(false)
}

fn payments(json: &Value) -> impl Iterator<Item = &Value> {
    json["payments"].as_array().into_iter().flatten()
}

/// Whether `send` only takes the place of a number.
fn holds_nothing(send: &Value) -> bool {
    let is_empty = |value: &Value| value.as_object().is_none_or(|values| values.is_empty());
    let no_values = send["values"].as_object().is_none_or(|stores| stores.values().all(is_empty));
    no_values && is_empty(&send["achievements"]) && payments(send).next().is_none() && send["records"].as_array().is_none_or(Vec::is_empty)
}

/// `send` as the service names it in `undone` and `left_out`, once it has a number.
fn name_of(send: &Value) -> Option<String> {
    Some(format!("{}/{}", send["stream"].as_str()?, send["sequence"].as_u64()?))
}

/// Whether `send` went without some of its values, which the service did not know (`left`). The award of a
/// medal can be there too, and never goes again.
fn left_some(send: &Value) -> bool {
    send["left"].as_array().into_iter().flatten().any(|left| {
        let (Some(store), Some(id)) = (left["store"].as_str(), left["id"].as_u64()) else { return false };
        let values = if store == "achievements" { &send[store] } else { &send["values"][store] };
        values.get(id.to_string()).is_some()
    })
}

/// Whether the service has `send`, counted or not: those that it names (`arrived`) surely. `None` when its
/// answer to the send may have been lost and `answer` does not say how far it has the send's stream.
fn is_sent(send: &Value, state: &Value, arrived: &[String], answer: &Value) -> Option<bool> {
    let (Some(stream), Some(sequence)) = (send["stream"].as_str(), send["sequence"].as_u64()) else {
        return Some(false);
    };
    if name_of(send).is_some_and(|name| arrived.contains(&name)) {
        return Some(true);
    }
    let known = &state["streams"][stream];
    // A number after the end of its stream is no longer the send's: it goes again with another.
    if !known.is_object() || known["closed"].as_u64().is_some_and(|closed| sequence > closed) {
        return Some(false);
    }
    if state["stream"] == stream && let Some(last) = answer["sequence"].as_u64() {
        return Some(sequence <= last);
    }
    (sequence <= known["last"].as_u64().unwrap_or(0)).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_accounts::{Moment, confirm, mark};
    use crate::test_support::TempFolder;
    use serde_json::json;

    const AT: u64 = 2000;

    struct Save(TempFolder);

    impl Save {
        /// A save of the progress that started at `AT`, whose base has 900 of experience.
        fn new(name: &str) -> Self {
            let save = Self(TempFolder::new(name));
            mark(&save.0, 42, false).unwrap();
            confirm(&save.0, 42, Moment { started_at: AT, revision: 1, generation: 2 }).unwrap();
            save.state(json!({ "s": { "last": 1, "top": 1 } }));
            save.base(json!({ "counted": 1 }));
            save.send(1, json!({ "stream": "s", "sequence": 1, "payments": [{ "id": "p1", "normal": 900, "event": 0 }] }));
            save
        }

        fn put(&self, file: &str, mut json: Value) {
            json["format"] = json!(1);
            save_files::write_kept(&self.0.join("azura-save").join(file), &json);
        }

        fn state(&self, streams: Value) {
            self.put("sends/2000/state.json", json!({ "stream": "s", "streams": streams }));
        }

        fn base(&self, mut more: Value) {
            more["started_at"] = json!(AT);
            more["values"] = json!({ "persistent": { "527": 900 } });
            self.put("agreed.json", more);
        }

        fn send(&self, number: u64, json: Value) {
            self.put(&format!("sends/2000/{number}.json"), json);
        }

        fn notes(&self, whose: &str, ids: &[&str], amount: i64) {
            let payments: Vec<_> = ids.iter().map(|id| json!({ "id": id, "normal": amount, "event": 0 })).collect();
            self.put("sends/payments.json", json!({ "for": whose, "after": 0, "payments": payments }));
        }

        /// With `xp` in the save, and the service having its stream up to `last` and its first send taken off.
        fn waits(&self, xp: u64, last: Option<u64>) -> Option<bool> {
            self.waits_with(xp, last, json!({ "undone": [{ "stream": "s", "sequence": 1, "undone": true, "by": "system" }] }))
        }

        /// The same with the lists `named` of sends in the service's answer.
        fn waits_with(&self, xp: u64, last: Option<u64>, named: Value) -> Option<bool> {
            let read = progress::read_output(&progress::as_printed(&json!({
                "table": 2, "state": "progress", "level": 5, "chapters": { "campaign": { "done": 1, "total": 31 } },
                "values": { "persistent": { "527": xp }, "profile": {}, "extras": {} }, "achievements": {},
            })))
            .unwrap();
            let mut answer = json!({
                "state": "started", "generation": 2, "started_at": AT, "revision": 5, "values": {}, "achievements": {},
            });
            answer.as_object_mut().unwrap().extend(named.as_object().unwrap().clone());
            if let Some(last) = last {
                answer["sequence"] = json!(last);
            }
            something_waits(&self.0, &read, &answer)
        }
    }

    #[test]
    fn a_send_that_is_not_counted_does_not_wait() {
        let save = Save::new("left-uncounted");
        assert_eq!((save.waits(900, Some(1)), save.waits(900, None)), (Some(false), Some(false)));
        // Its answer was lost: the service names it all the same.
        save.state(json!({ "s": { "last": 0, "top": 1 } }));
        assert_eq!((save.waits(900, Some(1)), save.waits(900, None)), (Some(false), Some(false)));
        // What the save has and no file explains says nothing.
        assert_eq!(save.waits(901, Some(1)), None);
        // What it had before the account's came lower was all sent.
        save.base(json!({ "counted": 1, "save": { "values": { "persistent": { "527": 1200 } } } }));
        assert_eq!((save.waits(1200, Some(1)), save.waits(1201, Some(1))), (Some(false), None));
    }

    #[test]
    fn a_send_that_counts_without_some_values_does_not_wait() {
        let named = || json!({ "undone": [], "left_out": [{ "stream": "s", "sequence": 1, "left_out": true }] });
        let save = Save::new("left-some-out");
        assert_eq!((save.waits_with(900, Some(1), named()), save.waits_with(900, None, named())), (Some(false), Some(false)));
        // Its answer was lost: the service names it all the same.
        save.state(json!({ "s": { "last": 0, "top": 1 } }));
        assert_eq!(save.waits_with(900, None, named()), Some(false));
        assert_eq!(save.waits_with(900, None, json!({ "undone": [] })), None, "nobody names it");
        // Another that did not arrive waits all the same.
        save.base(json!({ "counted": 2 }));
        save.send(2, json!({ "payments": [{ "id": "p2", "normal": 50, "event": 0 }] }));
        assert_eq!(save.waits_with(950, Some(1), named()), Some(true));
        // It counts, so what the service did not know of it may still go again, unless it is taken off too.
        save.base(json!({ "counted": 1 }));
        save.send(1, json!({ "stream": "s", "sequence": 1, "values": { "persistent": { "600": 1 } }, "left": [{ "store": "persistent", "id": 600 }] }));
        assert_eq!(save.waits_with(900, Some(1), named()), None);
        let mut both = named();
        both["undone"] = json!([{ "stream": "s", "sequence": 1, "undone": true }]);
        assert_eq!(save.waits_with(900, Some(1), both), Some(false));
    }

    #[test]
    fn a_send_that_the_service_does_not_have_waits() {
        let payment = json!([{ "id": "p2", "normal": 50, "event": 0 }]);
        let save = Save::new("left-waiting");
        save.base(json!({ "counted": 2 }));
        // With no number yet.
        save.send(2, json!({ "payments": payment }));
        assert_eq!((save.waits(950, Some(1)), save.waits(950, None)), (Some(true), Some(true)));
        // With one, the service says whether it arrived.
        save.send(2, json!({ "stream": "s", "sequence": 2, "payments": payment }));
        assert_eq!((save.waits(900, Some(1)), save.waits(900, Some(2)), save.waits(900, None)), (Some(true), Some(false), None));
        // An empty one only takes a number.
        save.send(2, json!({ "stream": "s", "sequence": 2, "values": { "persistent": {} }, "achievements": {}, "payments": [] }));
        assert_eq!(save.waits(900, Some(1)), Some(false));
        // A stream that ended before it: it goes again.
        save.send(2, json!({ "stream": "old", "sequence": 2, "achievements": { "5": 1 } }));
        save.state(json!({ "s": { "last": 1, "top": 1 }, "old": { "last": 1, "top": 2, "closed": 1 } }));
        assert_eq!(save.waits(900, Some(1)), Some(true));
    }

    #[test]
    fn a_payment_in_no_send_waits() {
        let save = Save::new("left-notes");
        save.notes("2000", &["p1"], 900);
        assert_eq!(save.waits(900, Some(1)), Some(false), "it is in a send");
        save.notes("2000", &["p1", "p2"], 900);
        assert_eq!(save.waits(950, Some(1)), Some(true));
        save.notes("1000", &["p2"], 900);
        assert_eq!(save.waits(900, Some(1)), Some(false), "of an earlier progress");
        save.notes("2000", &["p2"], -20);
        assert_eq!(save.waits(900, Some(1)), Some(false), "a penalty is not earned");
    }

    #[test]
    fn values_that_the_service_did_not_know_are_not_said_to_be_saved() {
        let save = Save::new("left-partial");
        let partial = |sequence: u64, store: &str| {
            json!({ "stream": "s", "sequence": sequence, "values": { "persistent": { "600": 1 } }, "achievements": {}, "left": [{ "store": store, "id": 600 }] })
        };
        save.base(json!({ "counted": 2 }));
        save.send(2, partial(2, "persistent"));
        assert_eq!(save.waits(900, Some(2)), None);
        // The award of a medal never goes again.
        save.send(2, partial(2, "awards"));
        assert_eq!(save.waits(900, Some(2)), Some(false));
        // They went in a later send, which waits until the service has it.
        save.send(2, partial(2, "persistent"));
        save.base(json!({ "counted": 3 }));
        save.send(3, json!({ "stream": "s", "sequence": 3, "values": { "persistent": { "600": 1 } }, "again": [2] }));
        assert_eq!((save.waits(900, Some(2)), save.waits(900, Some(3))), (Some(true), Some(false)));
        // Of one that is not counted nothing goes again.
        save.base(json!({ "counted": 1 }));
        save.send(1, partial(1, "persistent"));
        assert_eq!(save.waits(900, Some(1)), Some(false));
    }

    #[test]
    fn what_cannot_be_read_says_nothing_unless_something_else_waits() {
        let save = Save::new("left-damaged");
        let path = |file: &str| save.0.join("azura-save").join(file);
        let good = fs::read(path("sends/2000/1.json")).unwrap();
        fs::write(path("sends/2000/1.json"), "cut").unwrap();
        assert_eq!(save.waits(900, Some(1)), None);
        fs::write(path("sends/2000/1.copy"), &good).unwrap();
        assert_eq!(save.waits(900, Some(1)), Some(false));
        fs::write(path("sends/payments.json"), "cut").unwrap();
        assert_eq!(save.waits(900, Some(1)), None);
        save.base(json!({ "counted": 2 }));
        save.send(2, json!({ "payments": [{ "id": "p2", "normal": 50, "event": 0 }] }));
        assert_eq!(save.waits(900, Some(1)), Some(true));
        save.base(json!({ "counted": 1, "held_back": true }));
        fs::remove_file(path("sends/payments.json")).unwrap();
        assert_eq!(save.waits(900, Some(1)), None);
        for file in ["sends/2000/state.json", "agreed.json"] {
            save.base(json!({ "counted": 1 }));
            fs::write(path(file), "cut").unwrap();
            assert_eq!(save.waits(900, Some(1)), None, "{file}");
        }
    }
}
