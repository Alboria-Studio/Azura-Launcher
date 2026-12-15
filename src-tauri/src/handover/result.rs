//! The app's result file, `handover/result.json` in the launcher's data folder (contract section 5):
//! how the hand-over ended.
//!
//! The app writes it atomically, whenever it finishes, even after the launcher has stopped waiting,
//! so the launcher reads it while it waits and again at every start. [`evaluate`] turns the file
//! and how long the launcher has waited into what the launcher does next; it is pure, so every case
//! is tested here.

use serde::{Deserialize, Serialize};

/// The only result format this launcher reads.
pub const FORMAT: u64 = 1;
/// The only step the launcher takes part in, as the export and the result file name it.
pub const STEP: &str = "app";
/// How long the launcher waits for the app (section 3.5).
pub const WAIT_SECONDS: i64 = 10 * 60;

/// The file as the app writes it. Fields this launcher does not know are ignored.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ResultFile {
    pub format: u64,
    pub step: String,
    pub status: Status,
    #[serde(default)]
    pub app_version: Option<String>,
    #[serde(default)]
    pub signed_in: Option<bool>,
    #[serde(default)]
    pub error: Option<ResultError>,
}

/// The step's state in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Running,
    Done,
    Failed,
    Cancelled,
}

/// Why the step failed: a stable code (section 7) and a message.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ResultError {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

/// Reads the file's text. `None` when it is not a result of format 1 for the launcher's step: a
/// file being written is renamed into place whole, so a broken one is read as none and waited past,
/// and a file for any other step (the app's own step 2) is not the launcher's.
pub fn parse(text: &[u8]) -> Option<ResultFile> {
    let value: serde_json::Value = serde_json::from_slice(text).ok()?;
    if value.get("format").and_then(serde_json::Value::as_u64) != Some(FORMAT) {
        return None;
    }
    serde_json::from_value::<ResultFile>(value).ok().filter(|file| file.step == STEP)
}

/// What the launcher does next while it waits.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Outcome {
    Waiting,
    Done,
    Failed { error: ResultError },
    Cancelled,
    /// The app did not finish in time.
    Timeout,
}

/// What `file` (the result file, if one could be read) means after waiting `waited` seconds.
pub fn evaluate(file: Option<&ResultFile>, waited: i64) -> Outcome {
    match file.map(|file| file.status) {
        Some(Status::Done) => Outcome::Done,
        Some(Status::Failed) => Outcome::Failed { error: file.and_then(|file| file.error.clone()).unwrap_or_default() },
        Some(Status::Cancelled) => Outcome::Cancelled,
        _ if waited >= WAIT_SECONDS => Outcome::Timeout,
        _ => Outcome::Waiting,
    }
}

/// What a result file found at start means, before the signal is read: a late `done` is accepted,
/// and anything else is only logged, so the step is offered again.
#[derive(Debug, Clone, PartialEq)]
pub enum AtStart {
    Nothing,
    Done,
    Ended(Outcome),
}

/// [`AtStart`] for the file found at start.
pub fn at_start(file: Option<&ResultFile>) -> AtStart {
    match file {
        None => AtStart::Nothing,
        Some(file) if file.status == Status::Done => AtStart::Done,
        // Whatever else it says, the launcher no longer waits for it.
        Some(file) => AtStart::Ended(evaluate(Some(file), WAIT_SECONDS)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> ResultFile {
        parse(text.as_bytes()).expect("a result file")
    }

    #[test]
    fn the_contract_s_file_reads() {
        let done = file(
            r#"{ "format": 1, "step": "app", "status": "done", "app_version": "1.0.0",
                 "signed_in": true, "skipped_settings": ["…"], "error": null }"#,
        );
        assert_eq!(done.status, Status::Done);
        assert_eq!(done.signed_in, Some(true));
        for broken in ["", "{", r#"{ "format": 2, "step": "app", "status": "done" }"#, r#"{ "format": 1, "step": "app", "status": "maybe" }"#] {
            assert_eq!(parse(broken.as_bytes()), None, "{broken}");
        }
        // The app's own step 2 is not the launcher's.
        assert_eq!(parse(br#"{ "format": 1, "step": "sera", "status": "done" }"#), None);
    }

    #[test]
    fn the_launcher_waits_ten_minutes_and_ends_with_the_app_s_answer() {
        assert_eq!(evaluate(None, 0), Outcome::Waiting);
        assert_eq!(evaluate(None, WAIT_SECONDS - 1), Outcome::Waiting);
        assert_eq!(evaluate(None, WAIT_SECONDS), Outcome::Timeout);
        // A `running` file (the app never writes one for step 1) is waited past as none.
        let running = file(r#"{ "format": 1, "step": "app", "status": "running" }"#);
        assert_eq!(evaluate(Some(&running), 5), Outcome::Waiting);
        let done = file(r#"{ "format": 1, "step": "app", "status": "done" }"#);
        assert_eq!(evaluate(Some(&done), 5), Outcome::Done);
        let failed = file(r#"{ "format": 1, "step": "app", "status": "failed", "error": { "code": "sign_in_failed", "message": "No" } }"#);
        assert_eq!(evaluate(Some(&failed), 5), Outcome::Failed { error: ResultError { code: "sign_in_failed".into(), message: "No".into() } });
        let cancelled = file(r#"{ "format": 1, "step": "app", "status": "cancelled" }"#);
        assert_eq!(evaluate(Some(&cancelled), 5), Outcome::Cancelled);
        // A failure without its error still fails, with an empty code.
        let bare = file(r#"{ "format": 1, "step": "app", "status": "failed" }"#);
        assert_eq!(evaluate(Some(&bare), 5), Outcome::Failed { error: ResultError::default() });
    }

    #[test]
    fn at_start_a_late_done_counts_and_anything_else_has_ended() {
        assert_eq!(at_start(None), AtStart::Nothing);
        assert_eq!(at_start(Some(&file(r#"{ "format": 1, "step": "app", "status": "done" }"#))), AtStart::Done);
        let cancelled = file(r#"{ "format": 1, "step": "app", "status": "cancelled" }"#);
        assert_eq!(at_start(Some(&cancelled)), AtStart::Ended(Outcome::Cancelled));
        let running = file(r#"{ "format": 1, "step": "app", "status": "running" }"#);
        assert_eq!(at_start(Some(&running)), AtStart::Ended(Outcome::Timeout));
    }
}
