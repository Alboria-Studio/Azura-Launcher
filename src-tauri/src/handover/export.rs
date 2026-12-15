//! The export, `handover/handover.json` in the launcher's data folder (contract sections 4 and 6.2):
//! what the app needs to take over. The launcher writes it for step 1 only; the app keeps it, plays
//! Azura's Gears 3 from the paths it names, and writes it again itself for step 2, so every field
//! step 2 needs is written from 1.0. It holds no secret: no identity seed, no
//! token, no password. `identity.toml` is named by its path only, the account by its id and its
//! name, and the installation by its public key.
//!
//! [`build`] makes it from what the launcher already knows ([`Sources`]), reading only whether a few
//! files exist, so it is tested on real folder layouts; [`write`] writes it atomically, readable by
//! the player only.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::Serialize;


/// The export's format.
pub const FORMAT: u64 = 1;
/// Gears of War 3's title ID, the name of its files in the saves folder.
const TITLE_ID: &str = "4D5308AB";
/// The identity's file in the saves folder (alboria.rs).
const IDENTITY_FILE: &str = "identity.toml";
/// The mutator finds' file in the saves folder (section 4.1).
const FINDS_FILE: &str = "finds/4D5308AB.toml";
/// Where installed downloadable content lives in the saves folder (dlc.rs).
const CONTENT_DIR: [&str; 3] = ["0000000000000000", TITLE_ID, "00000002"];
/// Display names of the packages the launcher recognises, by the content ID at the start of their
/// folder's name: the four multiplayer map packs and RAAM's Shadow (dlc.rs).
const KNOWN_PACKAGES: [(&str, &str); 5] = [
    ("9ba6a0fd894515150b74027d026393740fafd665", "RAAM's Shadow"),
    ("a88137aa80ac7cc1560e7f1e820c090c21509a83", "Horde Command Pack"),
    ("34585bdddf18cf96034199dc9145a0f3e5a099a5", "Fenix Rising"),
    ("60db9e7e25775023069d0847a251f91c6ae031db", "Forces of Nature"),
    ("85f354e7ea1059d615958a024b01349eed30b6c3", "Versus Booster Pack"),
];

/// What the export is made from.
pub struct Sources {
    /// When it is written, ISO 8601 in UTC.
    pub written_at: String,
    pub launcher_version: String,
    pub bundle_id: String,
    /// The launcher's own `.app`, when it runs from one.
    pub app_path: Option<PathBuf>,
    pub data_folder: PathBuf,
    pub settings: crate::settings::Settings,
    /// The resolved saves folder (`SettingsPaths::saves_folder`), never a default constant.
    pub saves_folder: PathBuf,
    /// The signed-in account, when the launcher is signed in to Alboria.
    pub session: Option<SessionInfo>,
    /// The installation's Ed25519 public key (base64), from `identity.toml`, when there is one.
    pub installation_key: Option<String>,
    /// The player's copy as the launcher recognised it, when a known one is chosen.
    pub game: Option<GameCopy>,
}

/// Who is signed in.
pub struct SessionInfo {
    pub account_id: Option<u64>,
    pub gamertag: String,
    pub tag: u64,
}

/// The player's copy of the game, as `game_folder::check_folder` recognised it.
pub struct GameCopy {
    /// The SHA-256 of the build's `default.xex` in `versions.toml`: the one the launcher builds.
    pub xex_sha256: String,
    pub media_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Export {
    pub format: u64,
    /// Always `app`: the launcher's step.
    pub step: &'static str,
    pub written_at: String,
    pub launcher: LauncherPart,
    pub settings: SettingsPart,
    /// Present only when the launcher is signed in to Alboria: a local launcher leaves the whole
    /// object out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountPart>,
    pub game: GamePart,
}

#[derive(Debug, Serialize)]
pub struct LauncherPart {
    pub version: String,
    pub bundle_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_path: Option<String>,
    pub data_folder: String,
    /// The installation's public key, the same as the finds file's: the app and Sera match finds
    /// and devices with it. Not a secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installation_key: Option<String>,
}

/// The launcher's settings the app understands (section 4).
#[derive(Debug, Serialize)]
pub struct SettingsPart {
    pub ui_language: String,
    pub account: Option<String>,
    pub overlay_key: String,
    pub testing_builds: bool,
    pub tester: bool,
    pub minimize_while_playing: bool,
}

#[derive(Debug, Serialize)]
pub struct AccountPart {
    /// The account's id from the session answer (`account_id`), which tells the app whose sign-in
    /// to expect. Not a credential.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alboria_account_id: Option<u64>,
    /// The tagged name as the server shows it, `Gamertag#97`: shown only, never compared.
    pub display_name: String,
}

#[derive(Debug, Serialize)]
pub struct GamePart {
    pub game_folder: Option<String>,
    pub game_folder_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<String>,
    pub xex_sha256: Option<String>,
    pub game_language: Option<String>,
    pub saves_folder: String,
    pub saves_in_documents: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    pub settings_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finds_file: Option<String>,
    pub build_folder: String,
    pub runtime_folder: String,
    pub dlc: Vec<DlcPart>,
}

/// One installed package.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct DlcPart {
    pub content_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub folder: String,
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The content ID of an installed package's folder: the 40 hexadecimal digits its name starts
/// with, as the console names a package after its content ID (`34585BDD…A54D`). A folder named
/// otherwise keeps its own name, lowercased, so that it is still listed and copied.
fn content_id(folder_name: &str) -> String {
    let lower = folder_name.to_ascii_lowercase();
    match lower.get(..40) {
        Some(prefix) if prefix.bytes().all(|byte| byte.is_ascii_hexdigit()) => prefix.to_owned(),
        _ => lower,
    }
}

/// The installed packages in `saves`, sorted by folder.
fn installed_dlc(saves: &Path) -> Vec<DlcPart> {
    let dir = CONTENT_DIR.iter().fold(saves.to_path_buf(), |path, part| path.join(part));
    let Ok(entries) = fs::read_dir(&dir) else { return Vec::new() };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    folders.sort();
    folders
        .into_iter()
        .map(|folder| {
            let id = content_id(&folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default());
            let name = KNOWN_PACKAGES.iter().find(|(known, _)| *known == id).map(|(_, name)| (*name).to_owned());
            DlcPart { content_id: id, name, folder: text(&folder) }
        })
        .collect()
}

/// The export for `sources`.
pub fn build(sources: &Sources) -> Export {
    let settings = &sources.settings;
    let saves = &sources.saves_folder;
    let existing = |path: PathBuf| path.is_file().then(|| text(&path));
    let game_folder = settings.game_folder.as_deref().filter(|folder| !folder.is_empty());
    let kind = game_folder.map(|folder| if Path::new(folder).is_dir() { "folder" } else { "disc_image" });
    Export {
        format: FORMAT,
        step: super::result::STEP,
        written_at: sources.written_at.clone(),
        launcher: LauncherPart {
            version: sources.launcher_version.clone(),
            bundle_id: sources.bundle_id.clone(),
            app_path: sources.app_path.as_deref().map(text),
            data_folder: text(&sources.data_folder),
            installation_key: sources.installation_key.clone(),
        },
        settings: SettingsPart {
            ui_language: settings.ui_language.clone(),
            account: settings.account.clone(),
            overlay_key: settings.overlay_key.clone(),
            testing_builds: settings.testing_builds,
            tester: settings.tester,
            minimize_while_playing: settings.minimize_while_playing,
        },
        account: sources.session.as_ref().map(|session| AccountPart {
            alboria_account_id: session.account_id,
            display_name: format!("{}#{}", session.gamertag, session.tag),
        }),
        game: GamePart {
            game_folder: game_folder.map(str::to_owned),
            game_folder_kind: kind,
            media_id: sources.game.as_ref().and_then(|game| game.media_id.clone()),
            xex_sha256: sources.game.as_ref().map(|game| game.xex_sha256.clone()),
            game_language: settings.game_language.clone(),
            saves_folder: text(saves),
            saves_in_documents: settings.saves_in_documents,
            identity_file: existing(saves.join(IDENTITY_FILE)),
            settings_file: text(&sources.data_folder.join("runtime").join("azura.toml")),
            finds_file: existing(saves.join(FINDS_FILE)),
            build_folder: text(&sources.data_folder.join("build")),
            runtime_folder: text(&sources.data_folder.join("runtime")),
            dlc: installed_dlc(saves),
        },
    }
}

/// Writes `export` to `path` through a temporary file in the same folder, then renames it into
/// place, with mode 0600: the app never reads a half-written export, and no other user reads it.
pub fn write(path: &Path, export: &Export) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().ok_or_else(|| io::Error::other("the export has no folder"))?;
    fs::create_dir_all(dir)?;
    let json = serde_json::to_vec_pretty(export).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    let _ = fs::remove_file(&temporary);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
    file.write_all(&json)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempFolder;
    use std::os::unix::fs::PermissionsExt;

    fn settings(account: Option<&str>, game_folder: Option<&Path>) -> crate::settings::Settings {
        crate::settings::Settings {
            game_folder: game_folder.map(text),
            user_name: Some("Anya".into()),
            fullscreen: true,
            graphics: Default::default(),
            ui_language: "es".into(),
            game_language: Some("ESN".into()),
            game_language_chosen: true,
            achievements_view: "list".into(),
            seen_release_notes: None,
            gpu: None,
            saves_folder: String::new(),
            saves_default_folder: String::new(),
            saves_in_documents: false,
            minimize_while_playing: true,
            account: account.map(str::to_owned),
            overlay_key: "F2".into(),
            testing_builds: true,
            tester: false,
        }
    }

    fn sources(data: &Path, saves: &Path) -> Sources {
        Sources {
            written_at: "2026-12-13T10:00:00Z".into(),
            launcher_version: "1.0.0".into(),
            bundle_id: "com.gears3azura.launcher".into(),
            app_path: Some("/Applications/Azura Launcher.app".into()),
            data_folder: data.to_path_buf(),
            settings: settings(Some("alboria"), None),
            saves_folder: saves.to_path_buf(),
            session: Some(SessionInfo { account_id: Some(1234), gamertag: "Anya".into(), tag: 97 }),
            installation_key: Some("cHVibGlj".into()),
            game: None,
        }
    }

    /// A saves folder as a player's looks: the identity, two packages (one named as the console
    /// names it, one not), the finds and a file that is not a package.
    fn fill_saves(saves: &Path) {
        let content = saves.join("0000000000000000/4D5308AB/00000002");
        fs::create_dir_all(content.join("34585BDDDF18CF96034199DC9145A0F3E5A099A54D")).unwrap();
        fs::create_dir_all(content.join("Some Package")).unwrap();
        fs::write(content.join("loose.bin"), b"x").unwrap();
        fs::write(saves.join("identity.toml"), b"key_seed = \"secret\"\n").unwrap();
        fs::create_dir_all(saves.join("finds")).unwrap();
        fs::write(saves.join("finds/4D5308AB.toml"), b"format = 1\n").unwrap();
    }

    #[test]
    fn the_export_names_every_folder_and_no_secret() {
        let data = TempFolder::new("handover-export-data");
        let saves = data.join("Saves");
        fill_saves(&saves);
        let export = build(&sources(&data, &saves));
        let json = serde_json::to_string(&export).unwrap();
        assert!(!json.contains("secret"), "the identity's content never goes into the export");
        assert_eq!(export.step, "app");
        let account = export.account.as_ref().unwrap();
        assert_eq!(account.alboria_account_id, Some(1234));
        assert_eq!(account.display_name, "Anya#97");
        assert_eq!(export.launcher.installation_key.as_deref(), Some("cHVibGlj"));
        let value = serde_json::to_value(&export).unwrap();
        assert_eq!(value["account"]["alboria_account_id"], 1234, "the id is a number");
        assert_eq!(export.game.saves_folder, text(&saves));
        assert_eq!(export.game.identity_file, Some(text(&saves.join("identity.toml"))));
        assert_eq!(export.game.finds_file, Some(text(&saves.join("finds/4D5308AB.toml"))));
        assert_eq!(export.game.settings_file, text(&data.join("runtime/azura.toml")));
        assert_eq!(export.game.build_folder, text(&data.join("build")));
        let content = saves.join("0000000000000000/4D5308AB/00000002");
        assert_eq!(
            export.game.dlc,
            vec![
                DlcPart {
                    content_id: "34585bdddf18cf96034199dc9145a0f3e5a099a5".into(),
                    name: Some("Fenix Rising".into()),
                    folder: text(&content.join("34585BDDDF18CF96034199DC9145A0F3E5A099A54D")),
                },
                DlcPart { content_id: "some package".into(), name: None, folder: text(&content.join("Some Package")) },
            ]
        );
        assert_eq!(export.settings.ui_language, "es");
        assert!(export.settings.testing_builds);
    }

    #[test]
    fn the_saves_folder_is_the_resolved_one_in_each_of_its_places() {
        let data = TempFolder::new("handover-export-places");
        // The launcher's own Saves/, a folder the player chose, and Documents left from the move.
        let chosen = TempFolder::new("handover-export-chosen");
        for (saves, in_documents) in [(data.join("Saves"), false), (chosen.to_path_buf(), false), (data.join("Documents/Games Saves/Gears3-Azura"), true)] {
            fs::create_dir_all(&saves).unwrap();
            let mut sources = sources(&data, &saves);
            sources.settings.saves_in_documents = in_documents;
            let export = build(&sources);
            assert_eq!(export.game.saves_folder, text(&saves));
            assert_eq!(export.game.saves_in_documents, in_documents);
            // Nothing there yet: no identity, no finds, no packages.
            assert_eq!(export.game.identity_file, None);
            assert_eq!(export.game.finds_file, None);
            assert!(export.game.dlc.is_empty());
        }
    }

    #[test]
    fn a_local_launcher_exports_no_account_and_a_game_names_its_kind() {
        let data = TempFolder::new("handover-export-local");
        let game = TempFolder::new("handover-export-game");
        let image = game.join("Gears3.iso");
        fs::write(&image, b"iso").unwrap();
        let mut sources = sources(&data, &data.join("Saves"));
        sources.session = None;
        sources.installation_key = None;
        sources.settings = settings(Some("local"), Some(&*game));
        sources.game = Some(GameCopy { xex_sha256: "ab".repeat(32), media_id: Some("58122AD6".into()) });
        let export = build(&sources);
        let json = serde_json::to_value(&export).unwrap();
        assert!(json.get("account").is_none(), "a local launcher leaves the whole account out");
        assert!(json["launcher"].get("installation_key").is_none());
        assert_eq!(json["settings"]["account"], "local");
        assert_eq!(json["game"]["game_folder_kind"], "folder");
        assert_eq!(json["game"]["xex_sha256"], "ab".repeat(32));
        assert_eq!(json["game"]["media_id"], "58122AD6");
        assert_eq!(json["step"], "app");
        sources.settings = settings(Some("local"), Some(image.as_path()));
        assert_eq!(build(&sources).game.game_folder_kind, Some("disc_image"));
        sources.settings = settings(None, None);
        let none = serde_json::to_value(build(&sources)).unwrap();
        assert_eq!(none["game"]["game_folder"], serde_json::Value::Null);
        assert_eq!(none["game"]["game_folder_kind"], serde_json::Value::Null);
    }

    #[test]
    fn the_export_is_written_whole_and_private() {
        let data = TempFolder::new("handover-export-write");
        let path = data.join("handover/handover.json");
        write(&path, &build(&sources(&data, &data.join("Saves")))).unwrap();
        // Written again over the first one.
        write(&path, &build(&sources(&data, &data.join("Saves")))).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(written["format"], 1);
        assert_eq!(written["step"], "app");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!path.with_extension("json.tmp").exists());
    }
}
