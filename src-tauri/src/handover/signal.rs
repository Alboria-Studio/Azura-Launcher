//! The signal: `handover.json` on the download host, which says whether the hand-over to the
//! Alboria app is open (alboria-notes: `alboria-app/azura-handover.md`, section 2). The launcher
//! takes part in its step 1 only; anything the signal says about step 2 (`sera`) is ignored, as
//! any field it does not know.
//!
//! It is signed with the updater's minisign key, in the updater's own format: `handover.json.sig`
//! is the minisign signature file encoded in base64, as `tauri signer sign` writes it, and the
//! public key is the one in `tauri.conf.json` (`plugins.updater.pubkey`), also in base64. An absent,
//! unsigned, altered or unreadable signal, or one whose `format` is not 1, means nothing happens:
//! that is how the hand-over stays dormant until our server opens it.
//!
//! A published signal that opens the step also names Alboria's Team ID (`app.team_id`), which the app
//! must be signed with; without it the signal is invalid. The development launcher reads a signal
//! of its own, signed with a development key, whose app is signed ad hoc and has no Team ID.
//!
//! What the launcher does with a valid signal is decided by [`decide`], a pure function of the
//! signal, what this launcher has already done and the date, so every case is tested here.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};

use super::time;

/// The only signal format this launcher reads.
pub const FORMAT: u64 = 1;
/// The host every published download comes from: the signal's installer URL must name it.
pub const DOWNLOAD_HOST: &str = "updates.alboria.org";

/// The signal, as far as this launcher reads it. Fields it does not know are ignored, so a later
/// signal may add optional ones (contract section 8).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Signal {
    pub format: u64,
    #[serde(default)]
    pub app: Option<AppStep>,
}

/// The signal's `app` object: step 1, and where the app's installer is.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AppStep {
    #[serde(default)]
    pub open: bool,
    /// A UTC date (`2027-03-01`) from which the step runs at start without asking.
    #[serde(default)]
    pub automatic_from: Option<String>,
    /// The oldest macOS the app runs on (`26.0`).
    #[serde(default)]
    pub min_macos: Option<String>,
    /// The Apple Team ID the app is signed with (`ABCDE12345`): the published launcher refuses an
    /// app signed by anyone else.
    #[serde(default)]
    pub team_id: Option<String>,
    #[serde(default)]
    pub installer: Option<Installer>,
}

/// The app's installer: a zip holding `Alboria App.app`, its size, SHA-256 and the app's version.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Installer {
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub version: String,
}

/// What a valid signal asks of this launcher now: the hand-over is offered, and from its date it
/// starts by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub automatic: bool,
}

/// Checks `data` against `signature` (the `.sig` file's text) with any of `public_keys`, all in the
/// updater's base64 format. Legacy (not prehashed) signatures are accepted, as the updater plugin
/// accepts them for the launcher's own updates.
pub fn verify(data: &[u8], signature: &str, public_keys: &[String]) -> bool {
    let Some(signature) = decode_base64_text(signature).and_then(|text| minisign_verify::Signature::decode(&text).ok())
    else {
        return false;
    };
    public_keys.iter().any(|key| {
        decode_base64_text(key)
            .and_then(|text| minisign_verify::PublicKey::decode(&text).ok())
            .is_some_and(|key| key.verify(data, &signature, true).is_ok())
    })
}

/// Base64 that holds text (a minisign file), or `None`.
fn decode_base64_text(encoded: &str) -> Option<String> {
    String::from_utf8(BASE64.decode(encoded.trim()).ok()?).ok()
}

/// Reads a signal that has already been verified. `None` when it is not JSON, not a signal, or of
/// a format other than [`FORMAT`], or when a published signal (`dev` false) opens the hand-over
/// without a valid `app.team_id`: each is the same as no signal at all.
pub fn parse(data: &[u8], dev: bool) -> Option<Signal> {
    let value: serde_json::Value = serde_json::from_slice(data).ok()?;
    if value.get("format").and_then(serde_json::Value::as_u64) != Some(FORMAT) {
        return None;
    }
    let signal: Signal = serde_json::from_value(value).ok()?;
    let opens = signal.app.as_ref().is_some_and(|app| app.open);
    if !dev && opens && signal.team_id().is_none() {
        log::warn!("The hand-over signal opens the hand-over without a valid app.team_id: ignored.");
        return None;
    }
    Some(signal)
}

impl Signal {
    /// The Team ID the app must be signed with, when the signal names a valid one: ten capital
    /// letters and digits, as Apple writes it.
    pub fn team_id(&self) -> Option<&str> {
        let team_id = self.app.as_ref()?.team_id.as_deref()?;
        (team_id.len() == 10 && team_id.bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())).then_some(team_id)
    }
}

/// Whether `url` may be downloaded from: `https` on [`DOWNLOAD_HOST`]. The development launcher
/// (`local` true) also takes a `file://` path and `http` on this computer (`127.0.0.1` or
/// `localhost`), for an app built on this Mac.
pub fn allowed_url(url: &str, local: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    if url.scheme() == "file" {
        return cfg!(any(feature = "dev", test)) && local && url.host_str().is_none_or(str::is_empty) && url.to_file_path().is_ok();
    }
    let host = url.host_str().unwrap_or_default();
    let published = url.scheme() == "https" && host == DOWNLOAD_HOST;
    let on_this_computer = local && matches!(url.scheme(), "http" | "https") && matches!(host, "127.0.0.1" | "localhost");
    url.username().is_empty() && url.password().is_none() && (published || on_this_computer)
}

/// Whether the installer the signal names can be used: an allowed URL, a size, a SHA-256 in hex
/// and a version. A step 1 whose installer is not usable stays closed.
pub fn installer_usable(installer: &Installer, local: bool) -> bool {
    allowed_url(&installer.url, local)
        && installer.size > 0
        && installer.sha256.len() == 64
        && installer.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        && semver::Version::parse(&installer.version).is_ok()
}

/// Whether a step whose `automatic_from` is `from` runs without asking on the UTC day `today`. A
/// date that cannot be read never makes it automatic.
fn automatic(from: Option<&str>, today: i64) -> bool {
    from.and_then(time::parse_date).is_some_and(|from| from <= today)
}

/// What to offer for a valid `signal`, when this launcher has already handed over (`app_done`) or
/// not, on the UTC day `today` (days since the Unix epoch). `local` is the development launcher,
/// which may install from this Mac. The hand-over is offered while it is open, has a usable
/// installer and has not been done.
pub fn decide(signal: &Signal, app_done: bool, today: i64, local: bool) -> Option<Offer> {
    let app = signal.app.as_ref().filter(|app| app.open && !app_done)?;
    if !app.installer.as_ref().is_some_and(|installer| installer_usable(installer, local)) {
        log::warn!("The hand-over signal opens the hand-over without a usable installer: nothing is offered.");
        return None;
    }
    Some(Offer { automatic: automatic(app.automatic_from.as_deref(), today) })
}

#[cfg(test)]
pub mod test_signing {
    //! Minisign signatures made in tests, in the updater's format, with keys made from a seed: the
    //! same files `tauri signer` writes (checked against one it wrote, in `signal::tests`).

    use super::BASE64;
    use base64::Engine;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// A key pair for tests and its minisign key number.
    pub struct TestKey {
        pair: Ed25519KeyPair,
        number: [u8; 8],
    }

    impl TestKey {
        pub fn new(seed: u8) -> Self {
            let pair = Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).expect("a test key");
            Self { pair, number: [seed, 1, 2, 3, 4, 5, 6, 7] }
        }

        /// The public key, as `tauri.conf.json` holds it.
        pub fn public_key(&self) -> String {
            let mut raw = b"Ed".to_vec();
            raw.extend_from_slice(&self.number);
            raw.extend_from_slice(self.pair.public_key().as_ref());
            let text = format!("untrusted comment: minisign public key: test\n{}\n", BASE64.encode(raw));
            BASE64.encode(text)
        }

        /// `data`'s signature, as `tauri signer sign` writes the `.sig` file.
        pub fn sign(&self, data: &[u8]) -> String {
            let signature = self.pair.sign(data);
            let trusted = "timestamp:1765620000\tfile:handover.json";
            let mut global = signature.as_ref().to_vec();
            global.extend_from_slice(trusted.as_bytes());
            let mut raw = b"Ed".to_vec();
            raw.extend_from_slice(&self.number);
            raw.extend_from_slice(signature.as_ref());
            let text = format!(
                "untrusted comment: signature from tauri secret key\n{}\ntrusted comment: {trusted}\n{}\n",
                BASE64.encode(raw),
                BASE64.encode(self.pair.sign(&global))
            );
            BASE64.encode(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_signing::TestKey;
    use super::*;

    const SIGNAL: &str = r#"{
        "format": 1,
        "app": {
            "open": true,
            "automatic_from": "2027-03-01",
            "min_macos": "26.0",
            "team_id": "ABCDE12345",
            "installer": {
                "url": "https://updates.alboria.org/app/Alboria-1.0.0.zip",
                "size": 123456789,
                "sha256": "4e5d00b8f584f42951344b26a2ae8292bb30c7634b1a75cec0c70a80b3f8f790",
                "version": "1.0.0"
            }
        }
    }"#;

    fn day(date: &str) -> i64 {
        time::parse_date(date).unwrap()
    }

    #[test]
    fn a_signal_signed_with_the_key_is_accepted_and_any_change_refused() {
        let key = TestKey::new(7);
        let signature = key.sign(SIGNAL.as_bytes());
        assert!(verify(SIGNAL.as_bytes(), &signature, &[key.public_key()]));
        // Altered by one character, signed by another key, or not signed at all: refused.
        let altered = SIGNAL.replace("\"26.0\"", "\"16.0\"");
        assert_ne!(altered, SIGNAL);
        assert!(!verify(altered.as_bytes(), &signature, &[key.public_key()]));
        assert!(!verify(SIGNAL.as_bytes(), &TestKey::new(8).sign(SIGNAL.as_bytes()), &[key.public_key()]));
        for broken in ["", "not base64 !", &BASE64.encode("not a signature")] {
            assert!(!verify(SIGNAL.as_bytes(), broken, &[key.public_key()]), "{broken}");
        }
        // Any of several keys will do.
        assert!(verify(SIGNAL.as_bytes(), &signature, &["broken".into(), TestKey::new(9).public_key(), key.public_key()]));
        assert!(!verify(SIGNAL.as_bytes(), &signature, &[]));
    }

    /// A file signed by `tauri signer sign` (CLI 2.12.1, with a throwaway key made by `tauri signer
    /// generate`), so the format checked here is the one the publishing tools write.
    #[test]
    fn a_signature_written_by_tauri_signer_is_accepted() {
        let data = include_bytes!("../../tests/fixtures/handover/tauri-signed.json");
        let signature = include_str!("../../tests/fixtures/handover/tauri-signed.json.sig");
        let key = include_str!("../../tests/fixtures/handover/tauri-signer.key.pub").trim().to_owned();
        assert!(verify(data, signature, std::slice::from_ref(&key)));
        let mut altered = data.to_vec();
        altered[0] ^= 1;
        assert!(!verify(&altered, signature, &[key]));
    }

    /// The published reading, which needs a Team ID.
    fn published(data: impl AsRef<[u8]>) -> Option<Signal> {
        parse(data.as_ref(), false)
    }

    #[test]
    fn only_format_1_reads_and_missing_steps_are_closed() {
        let signal = published(SIGNAL).unwrap();
        assert!(signal.app.as_ref().unwrap().open);
        assert_eq!(published(br#"{ "format": 1 }"#), Some(Signal { format: 1, app: None }));
        for other in [r#"{ "format": 2, "app": { "open": true } }"#, r#"{ "app": { "open": true } }"#, "[]", "{", ""] {
            assert_eq!(published(other), None, "{other}");
        }
        // Fields a later signal adds are ignored.
        assert!(published(br#"{ "format": 1, "news": "x", "app": { "open": false, "extra": 1 } }"#).is_some());
    }

    #[test]
    fn a_published_signal_that_opens_a_step_names_a_valid_team_id() {
        assert_eq!(published(SIGNAL).unwrap().team_id(), Some("ABCDE12345"));
        for team_id in [r#""team_id": null,"#, "", r#""team_id": "abcde12345","#, r#""team_id": "ABCDE1234","#, r#""team_id": "ABCDE-2345","#] {
            let signal = SIGNAL.replace(r#""team_id": "ABCDE12345","#, team_id);
            assert_eq!(published(&signal), None, "{team_id}");
            // The development launcher's own signal has none.
            assert!(parse(signal.as_bytes(), true).is_some(), "{team_id}");
        }
        // A closed signal needs none.
        assert!(published(br#"{ "format": 1, "app": { "open": false } }"#).is_some());
    }

    #[test]
    fn downloads_come_only_from_the_download_host_over_https() {
        assert!(allowed_url("https://updates.alboria.org/app/Alboria-1.0.0.zip", false));
        for refused in [
            "http://updates.alboria.org/app/Alboria-1.0.0.zip",
            "https://updates.alboria.org.evil.example/app.zip",
            "https://evil.example/updates.alboria.org/app.zip",
            "https://user:pass@updates.alboria.org/app.zip",
            "file:///Users/me/Alboria.zip",
            "http://127.0.0.1:8770/app.zip",
            "not a url",
        ] {
            assert!(!allowed_url(refused, false), "{refused}");
        }
        // The development launcher's local test also downloads from this computer, and only from it.
        assert!(allowed_url("http://127.0.0.1:8770/app.zip", true));
        assert!(allowed_url("http://localhost:8770/app.zip", true));
        assert!(allowed_url("file:///Users/me/Alboria.zip", true));
        assert!(!allowed_url("file://server/share/Alboria.zip", true));
        assert!(!allowed_url("http://192.168.1.2:8770/app.zip", true));
    }

    #[test]
    fn step_1_is_offered_while_open_and_not_done_and_runs_by_itself_from_its_date() {
        let signal = published(SIGNAL).unwrap();
        let before = decide(&signal, false, day("2027-02-28"), false);
        assert_eq!(before, Some(Offer { automatic: false }));
        assert_eq!(decide(&signal, false, day("2027-03-01"), false), Some(Offer { automatic: true }));
        assert_eq!(decide(&signal, false, day("2027-06-01"), false), Some(Offer { automatic: true }));
        // Done once, never again.
        assert_eq!(decide(&signal, true, day("2027-03-01"), false), None);
        // Closed.
        let closed = published(SIGNAL.replace("\"open\": true", "\"open\": false").as_bytes()).unwrap();
        assert_eq!(decide(&closed, false, day("2027-03-01"), false), None);
        // No date, or one that cannot be read, never runs by itself.
        let no_date = published(SIGNAL.replace("\"2027-03-01\"", "null").as_bytes()).unwrap();
        assert_eq!(decide(&no_date, false, day("2030-01-01"), false), Some(Offer { automatic: false }));
        let bad_date = published(SIGNAL.replace("2027-03-01", "March").as_bytes()).unwrap();
        assert_eq!(decide(&bad_date, false, day("2030-01-01"), false), Some(Offer { automatic: false }));
    }

    #[test]
    fn step_1_without_a_usable_installer_stays_closed() {
        for (from, to) in [
            ("https://updates.alboria.org/app/Alboria-1.0.0.zip", "https://evil.example/Alboria.zip"),
            ("\"size\": 123456789", "\"size\": 0"),
            ("4e5d00b8f584f42951344b26a2ae8292bb30c7634b1a75cec0c70a80b3f8f790", "abc"),
            ("\"version\": \"1.0.0\"", "\"version\": \"one\""),
        ] {
            let signal = published(SIGNAL.replace(from, to).as_bytes()).unwrap();
            assert_eq!(decide(&signal, false, day("2027-03-01"), false), None, "{to}");
        }
        let without = parse(br#"{ "format": 1, "app": { "open": true } }"#, true).unwrap();
        assert_eq!(decide(&without, false, day("2027-03-01"), false), None);
    }

    #[test]
    fn a_sera_object_is_ignored() {
        // The launcher has no step 2: a signal that also names one reads as step 1 alone.
        let with_sera = SIGNAL.replacen("\"app\": {", r#""sera": { "open": true, "automatic_from": "2027-01-01" }, "app": {"#, 1);
        let signal = published(&with_sera).unwrap();
        assert_eq!(decide(&signal, false, day("2027-02-01"), false), Some(Offer { automatic: false }));
        assert_eq!(decide(&signal, true, day("2027-02-01"), false), None);
        assert_eq!(published(br#"{ "format": 1, "sera": { "open": true } }"#), Some(Signal { format: 1, app: None }));
    }
}
