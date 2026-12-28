//! Reads and writes the launcher's settings.
//!
//! They live in two files under the app data folder
//! (`~/Library/Application Support/com.gears3azura.launcher/` on macOS):
//!
//! - `runtime/azura.toml`: the runtime's own config file, which the runtime reads from beside its
//!   executable. It holds every setting that changes how the game runs, under the runtime's
//!   setting (cvar) names. The in-game settings menu (F4) writes to it too, so the launcher only
//!   ever rewrites its own keys and keeps everything else, comments included.
//! - `launcher.toml`: what only the launcher uses (interface language, chosen preset, which game
//!   language was picked, how the Achievements section shows them, and the saves folder, which the runtime receives on the command line;
//!   see `saves.rs`), and the update channel: the Testing builds setting and whether the signed-in
//!   account is a tester (`update_channel.rs`). The game language also reaches the runtime as `user_language`, and as
//!   `user_country`, the console's country, which the game weighs with the language to pick a
//!   regional variant (Spanish from Spain, ESN, or Latin American, ESM).
//!
//! Graphics values are passed through as found: a key missing from `azura.toml` is sent as
//! `null`, and the interface fills it from the selected preset (the preset table lives in
//! `src/graphics.js`, so it is not duplicated here).

use crate::legal_texts::{self, Document, Text};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{value, DocumentMut, Item};

/// Runtime config file, relative to the app data folder.
const RUNTIME_CONFIG: &str = "runtime/azura.toml";

/// Launcher-only config file, relative to the app data folder.
const LAUNCHER_CONFIG: &str = "launcher.toml";

/// Header written at the top of a new `azura.toml`.
const RUNTIME_CONFIG_HEADER: &str = "\
# Azura runtime settings.
#
# Written by the launcher and by the in-game settings menu (F4). Every key is a runtime setting
# (cvar) name; azura.default.toml, beside the runtime, documents all of them.
";

// Runtime setting names the launcher writes. They are defined by the ReXGlue SDK.
const KEY_GAME_DATA_ROOT: &str = "game_data_root";
const KEY_USER_NAME: &str = "user_name";
const KEY_USER_LANGUAGE: &str = "user_language";
const KEY_USER_COUNTRY: &str = "user_country";
const KEY_GPU_PLUGIN: &str = "gpu_plugin";
const KEY_FULLSCREEN: &str = "fullscreen";
/// How the game plays with others: "online" (Alboria, with System Link too) for a player with an
/// account, "system_link" (the local network only) for a local account.
const KEY_NETWORK_MODE: &str = "network_mode";
/// The key that opens the Alboria overlay in the game (a keybind of the runtime).
const KEY_OVERLAY_KEY: &str = "bind_alboria_overlay";
/// The keys the overlay can take: the function keys the game and the runtime leave free (F3, F4 and
/// F7 open the runtime's own overlays). The first is the default.
pub const OVERLAY_KEYS: [&str; 9] = ["F1", "F2", "F5", "F6", "F8", "F9", "F10", "F11", "F12"];

/// `key` when the overlay can take it, else the default.
fn overlay_key(key: Option<&str>) -> &'static str {
    key.and_then(|key| OVERLAY_KEYS.iter().find(|allowed| allowed.eq_ignore_ascii_case(key)))
        .copied()
        .unwrap_or(OVERLAY_KEYS[0])
}

/// `account` in `launcher.toml`: the player signed in to an Alboria account, or chose to play with
/// a local account. With neither, the welcome screen asks.
pub const ACCOUNT_ALBORIA: &str = "alboria";
pub const ACCOUNT_LOCAL: &str = "local";

/// The `network_mode` an account choice gives the game, or `None` to leave the key as it is.
fn network_mode(account: Option<&str>) -> Option<&'static str> {
    match account {
        Some(ACCOUNT_ALBORIA) => Some("online"),
        Some(ACCOUNT_LOCAL) => Some("system_link"),
        _ => None,
    }
}
/// Render resolution of the game's Video menu ("auto", "1280x720", "1920x1080" on macOS, "2560x1440"
/// or "3840x2160").
/// Defined by the runtime, which sets the draw resolution scale and texture memory from it.
const KEY_RENDER_RESOLUTION: &str = "render_resolution";
// What older launchers wrote in its place; the runtime now sets them itself at start-up.
const KEY_SCALE_X: &str = "draw_resolution_scale_x";
const LEGACY_KEYS: [&str; 4] = [
    KEY_SCALE_X,
    "draw_resolution_scale_y",
    "texture_cache_memory_limit_soft",
    "texture_cache_memory_limit_hard",
];

/// Console language ID (the SDK's `XLanguage`) for an engine language code. Czech and Hungarian
/// have none on the console: as on an Xbox 360 set to English in the Czech Republic or Hungary,
/// they are English, and the country (`console_country`) picks them.
fn console_language(code: &str) -> Option<i64> {
    Some(match code {
        "INT" | "CZE" | "HUN" => 1,
        "JPN" => 2,
        "DEU" => 3,
        "FRA" => 4,
        "ESN" | "ESM" => 5,
        "ITA" => 6,
        "KOR" => 7,
        "CHN" => 8,
        "PTB" => 9,
        "POL" => 11,
        "RUS" => 12,
        _ => return None,
    })
}

/// Console country ID (the SDK's country table in `xam_locale.cpp`) for an engine language code: the
/// country of that language's edition, so the game picks the variant the player chose rather than
/// another one of the same language (without a country the SDK reports the United States, and the
/// game looks for Latin American Spanish, ESM, before Spain's, ESN). English (INT) keeps the SDK's
/// default, the United States. Czech and Hungarian, which the console only has as countries, are
/// English with their country, and the runtime shows its own menus in them from that pair.
fn console_country(code: &str) -> Option<i64> {
    Some(match code {
        "ESN" => 31,  // Spain
        "ESM" => 71,  // Mexico
        "FRA" => 34,  // France
        "DEU" => 24,  // Germany
        "ITA" => 50,  // Italy
        "PTB" => 13,  // Brazil
        "POL" => 82,  // Poland
        "RUS" => 88,  // Russia
        "JPN" => 53,  // Japan
        "KOR" => 56,  // Korea
        "CHN" => 101, // Taiwan (traditional Chinese)
        "CZE" => 23,  // Czech Republic
        "HUN" => 42,  // Hungary
        _ => return None,
    })
}

/// GPU plugin the runtime needs to draw anything; written on every save.
const GPU_PLUGIN: &str = "xenos";

/// Graphics values as stored in `azura.toml`; `None` when the key is absent or has another type.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphicsValues {
    /// `render_resolution`, the same setting as the game's Video menu.
    pub render_resolution: Option<String>,
}

fn default_true() -> bool {
    true
}

/// How the Achievements section shows them when the player has not chosen: as a list.
const DEFAULT_ACHIEVEMENTS_VIEW: &str = "list";

fn default_achievements_view() -> String {
    DEFAULT_ACHIEVEMENTS_VIEW.into()
}

/// `render_resolution` for what an older launcher stored with the draw resolution `scale`: "auto"
/// when its render resolution followed the Mac, else the size of that scale (`None` for a scale
/// the menu lacks).
fn legacy_render_resolution(resolution_auto: bool, scale: i64) -> Option<String> {
    if resolution_auto {
        return Some("auto".into());
    }
    match scale {
        1 => Some("1280x720".into()),
        2 => Some("2560x1440".into()),
        3 => Some("3840x2160".into()),
        _ => None,
    }
}

/// Everything the interface reads and writes, exchanged with it as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Game folder (`game_data_root` in `azura.toml`).
    pub game_folder: Option<String>,
    /// Gamertag / player name (`user_name` in `azura.toml`).
    pub user_name: Option<String>,
    /// Display mode (`fullscreen` in `azura.toml`).
    pub fullscreen: bool,
    /// Graphics values found in `azura.toml`.
    #[serde(default)]
    pub graphics: GraphicsValues,
    /// Interface language: "auto" (follow the system) or a launcher locale code.
    pub ui_language: String,
    /// Engine language code of the game ("INT", "ESN", ...), when one is selected.
    pub game_language: Option<String>,
    /// Whether the user picked `game_language` (an automatic choice is recomputed per folder).
    pub game_language_chosen: bool,
    /// How the Achievements section shows them: "list", "badges" or "acts" (see
    /// `src/achievements.js`).
    #[serde(default = "default_achievements_view")]
    pub achievements_view: String,
    /// Launcher version whose "What's new" panel the player dismissed.
    #[serde(default)]
    pub seen_release_notes: Option<String>,
    /// Graphics card the game runs on, by its Vulkan UUID (see `gpus.rs`); `None` lets the game
    /// choose, as it always did.
    #[serde(default)]
    pub gpu: Option<String>,
    /// Folder that holds the saves. Read-only here: `save` keeps the stored one, and only moving
    /// the saves (`SettingsPaths::set_saves_folder`) changes it, so the interface may leave it out.
    #[serde(default)]
    pub saves_folder: String,
    /// The folder saves go to when the player has not chosen one (`saves::default_folder`), for
    /// the Saves page to offer it. Read-only: `save` ignores it.
    #[serde(default)]
    pub saves_default_folder: String,
    /// On macOS, whether the saves are still in Documents (`saves::documents_folder`), where they
    /// stay when the launcher could not move them out; the Saves page then offers the move.
    /// Read-only: `save` ignores it.
    #[serde(default)]
    pub saves_in_documents: bool,
    /// Whether the launcher minimizes itself while the game runs, so its window costs the game
    /// nothing to draw, and comes back when the game ends.
    #[serde(default = "default_true")]
    pub minimize_while_playing: bool,
    /// Whether the launcher prepares the game's shaders while it is open (`prepare.rs`).
    #[serde(default = "default_true")]
    pub prepare_shaders: bool,
    /// The account the player chose on the welcome screen: [`ACCOUNT_ALBORIA`] or
    /// [`ACCOUNT_LOCAL`]; `None` until they choose, also after updating from a launcher without
    /// accounts. It sets the game's `network_mode`.
    #[serde(default)]
    pub account: Option<String>,
    /// The key that opens the Alboria overlay in the game (`bind_alboria_overlay`): one of
    /// [`OVERLAY_KEYS`].
    #[serde(default = "default_overlay_key")]
    pub overlay_key: String,
    /// Testing builds: whether the player wants the next release's test builds
    /// (`update_channel.rs`). It counts only while `tester` is true.
    #[serde(default)]
    pub testing_builds: bool,
    /// Whether the signed-in Alboria account has the tester flag, as the service last said.
    /// Read-only here: `save` keeps the stored one, and only `set_tester` (from the service's
    /// answers) changes it, so the interface may leave it out. It is kept in `launcher.toml` so the
    /// update check at start, which runs before the launcher signs in, knows the channel.
    #[serde(default)]
    pub tester: bool,
}

fn default_overlay_key() -> String {
    OVERLAY_KEYS[0].to_string()
}

/// The part of [`Settings`] stored in `launcher.toml`. Every field has a default, so an old or
/// partial file still loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct LauncherFile {
    /// Written by older launchers (the render resolution followed the Mac); read only to carry
    /// that choice over to `render_resolution`.
    #[serde(default = "default_true", skip_serializing)]
    resolution_auto: bool,
    ui_language: String,
    game_language: Option<String>,
    game_language_chosen: bool,
    achievements_view: String,
    seen_release_notes: Option<String>,
    gpu: Option<String>,
    saves_folder: Option<String>,
    /// Whether the launcher has run its one-time move of the saves out of Documents on macOS
    /// (`saves::move_out_of_documents`), whatever its outcome, so it never runs again.
    saves_documents_move_done: bool,
    minimize_while_playing: bool,
    /// Missing in a file of an older launcher, which means yes (the struct's default).
    prepare_shaders: bool,
    account: Option<String>,
    /// The id of the Alboria account last signed in, which says whose save is played also offline
    /// (`save_accounts.rs`). `None` with a local account.
    account_id: Option<u64>,
    /// The accounts whose player closed, on this computer, the notice of what Azura sends to Alboria.
    /// Nothing of the progress of any other is sent (`account_save.rs`).
    progress_told: Vec<u64>,
    /// The versions of Alboria's terms and privacy notice last shown on this computer
    /// (`legal_texts.rs`).
    terms_shown: Option<String>,
    privacy_shown: Option<String>,
    /// The launcher was installed new here, and has not recorded yet the terms and the privacy notice
    /// that were in force: they are no change for this player.
    texts_to_learn: bool,
    testing_builds: bool,
    tester: bool,
}

impl Default for LauncherFile {
    fn default() -> Self {
        Self {
            resolution_auto: true,
            ui_language: "auto".into(),
            game_language: None,
            game_language_chosen: false,
            achievements_view: default_achievements_view(),
            seen_release_notes: None,
            gpu: None,
            saves_folder: None,
            saves_documents_move_done: false,
            minimize_while_playing: true,
            prepare_shaders: true,
            account: None,
            account_id: None,
            progress_told: Vec::new(),
            terms_shown: None,
            privacy_shown: None,
            texts_to_learn: false,
            testing_builds: false,
            tester: false,
        }
    }
}

/// Reads a file that may not exist yet; a missing file reads as empty.
fn read_optional(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

/// Writes a file by writing a sibling temporary file and renaming it over the target, so a crash
/// or a full disk never leaves a half-written config behind.
fn write_atomically(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("toml.tmp");
    fs::write(&temporary, contents)?;
    fs::rename(&temporary, path)
}

fn get_string(document: &DocumentMut, key: &str) -> Option<String> {
    document.get(key)?.as_str().map(str::to_owned)
}

fn get_integer(document: &DocumentMut, key: &str) -> Option<i64> {
    document.get(key)?.as_integer()
}

/// Sets `key` to `item`, or removes it when `item` is `None` (a value the interface left unset).
fn set_or_remove(document: &mut DocumentMut, key: &str, item: Option<Item>) {
    match item {
        Some(item) => document[key] = item,
        None => {
            document.remove(key);
        }
    }
}

/// Paths of the two config files under an app data folder.
pub struct SettingsPaths {
    runtime_config: PathBuf,
    launcher_config: PathBuf,
    /// The launcher's data folder, which holds the default saves folder on macOS.
    app_data: PathBuf,
}

impl SettingsPaths {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            runtime_config: app_data_dir.join(RUNTIME_CONFIG),
            launcher_config: app_data_dir.join(LAUNCHER_CONFIG),
            app_data: app_data_dir.to_path_buf(),
        }
    }

    fn load_launcher_file(&self) -> Result<LauncherFile, String> {
        let text = read_optional(&self.launcher_config).map_err(|e| e.to_string())?;
        Ok(toml::from_str(&text).unwrap_or_default())
    }

    fn save_launcher_file(&self, file: &LauncherFile) -> Result<(), String> {
        let text = toml::to_string(file).map_err(|e| e.to_string())?;
        write_atomically(&self.launcher_config, &text).map_err(|e| e.to_string())
    }

    /// Folder for the saves: the one chosen, or the default.
    pub fn saves_folder(&self) -> Result<PathBuf, String> {
        Ok(self.chosen_saves_folder()?.unwrap_or_else(|| self.default_saves_folder()))
    }

    /// The saves folder the player chose (or that the launcher kept for them), `None` when the
    /// saves are in the default folder.
    pub fn chosen_saves_folder(&self) -> Result<Option<PathBuf>, String> {
        Ok(self.load_launcher_file()?.saves_folder.map(PathBuf::from))
    }

    /// The folder saves go to when the player has not chosen one.
    pub fn default_saves_folder(&self) -> PathBuf {
        crate::saves::default_folder(&self.app_data)
    }

    /// Whether the one-time move of the saves out of Documents has run.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn documents_move_done(&self) -> Result<bool, String> {
        Ok(self.load_launcher_file()?.saves_documents_move_done)
    }

    /// Records that the one-time move of the saves out of Documents ran, and, with `kept`, the
    /// folder the saves stayed in as the saves folder, in one write.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn record_documents_move(&self, kept: Option<&Path>) -> Result<(), String> {
        let mut file = self.load_launcher_file()?;
        file.saves_documents_move_done = true;
        if let Some(folder) = kept {
            file.saves_folder = Some(folder.to_string_lossy().into_owned());
        }
        self.save_launcher_file(&file)
    }

    /// Records `folder` as the saves folder (after the saves have been moved there).
    pub fn set_saves_folder(&self, folder: &Path) -> Result<(), String> {
        let mut file = self.load_launcher_file()?;
        file.saves_folder = Some(folder.to_string_lossy().into_owned());
        self.save_launcher_file(&file)
    }

    /// Records whether the signed-in account has the tester flag (`tester` in the service's
    /// answer). Only writes the file when the value changes.
    pub fn set_tester(&self, tester: bool) -> Result<(), String> {
        let mut file = self.load_launcher_file()?;
        if file.tester == tester {
            return Ok(());
        }
        file.tester = tester;
        self.save_launcher_file(&file)
    }

    /// Records the id of the account that signed in, or that it is not known. Only writes the file
    /// when the value changes.
    pub fn set_account_id(&self, id: Option<u64>) -> Result<(), String> {
        let mut file = self.load_launcher_file()?;
        if file.account_id == id {
            return Ok(());
        }
        file.account_id = id;
        self.save_launcher_file(&file)
    }

    /// Whether the player of `account` was told, on this computer, what is sent of their progress.
    pub fn progress_told(&self, account: u64) -> Result<bool, String> {
        Ok(self.load_launcher_file()?.progress_told.contains(&account))
    }

    /// Records that the player of `account` was told.
    pub fn set_progress_told(&self, account: u64) -> Result<(), String> {
        let mut file = self.load_launcher_file()?;
        if file.progress_told.contains(&account) {
            return Ok(());
        }
        file.progress_told.push(account);
        self.save_launcher_file(&file)
    }

    /// Notes that the launcher is new on this computer when it has no settings of its own yet. Called
    /// when it starts, before anything writes them.
    pub fn note_first_start(&self) -> Result<(), String> {
        if self.launcher_config.exists() {
            return Ok(());
        }
        self.save_launcher_file(&LauncherFile { texts_to_learn: true, ..LauncherFile::default() })
    }

    /// Those of `texts`, the ones in force, that changed since this computer last showed them. A new
    /// installation records the first ones it hears of, which are no change.
    pub fn changed_texts(&self, texts: Vec<Text>) -> Result<Vec<Text>, String> {
        if self.load_launcher_file()?.texts_to_learn {
            let first: Vec<Text> =
                texts.iter().filter(|text| matches!(self.text_shown(text.document), Ok(None))).cloned().collect();
            self.set_texts_shown(&first)?;
            let mut file = self.load_launcher_file()?;
            if file.terms_shown.is_some() && file.privacy_shown.is_some() {
                file.texts_to_learn = false;
                self.save_launcher_file(&file)?;
            }
        }
        let (terms, privacy) = (self.text_shown(Document::Terms)?, self.text_shown(Document::Privacy)?);
        Ok(legal_texts::not_shown(texts, |document| match document {
            Document::Terms => terms.clone(),
            Document::Privacy => privacy.clone(),
        }))
    }

    /// The version of `document` last shown on this computer.
    pub fn text_shown(&self, document: Document) -> Result<Option<String>, String> {
        let file = self.load_launcher_file()?;
        Ok(match document {
            Document::Terms => file.terms_shown,
            Document::Privacy => file.privacy_shown,
        })
    }

    /// Records that this computer showed `texts`, unless it showed newer ones.
    pub fn set_texts_shown(&self, texts: &[Text]) -> Result<(), String> {
        let mut file = self.load_launcher_file()?;
        for text in texts.iter().filter(|text| legal_texts::is_date(&text.version)) {
            let shown = match text.document {
                Document::Terms => &mut file.terms_shown,
                Document::Privacy => &mut file.privacy_shown,
            };
            if shown.as_ref().is_none_or(|last| *last < text.version) {
                *shown = Some(text.version.clone());
            }
        }
        self.save_launcher_file(&file)
    }

    /// The Alboria account that plays, `None` with a local account or while its id is not known.
    pub fn playing_account(&self) -> Result<Option<u64>, String> {
        let file = self.load_launcher_file()?;
        Ok(file.account_id.filter(|_| file.account.as_deref() == Some(ACCOUNT_ALBORIA)))
    }

    /// Whether this launcher takes test builds: Testing builds on, and an Alboria account with the
    /// tester flag. A local account, or none, is never a tester.
    pub fn testing_channel(&self) -> Result<bool, String> {
        let file = self.load_launcher_file()?;
        let alboria = file.account.as_deref() == Some(ACCOUNT_ALBORIA);
        Ok(crate::update_channel::Channel::new(file.testing_builds, alboria && file.tester)
            == crate::update_channel::Channel::Testing)
    }

    /// Loads the settings; missing files and missing keys load as defaults.
    pub fn load(&self) -> Result<Settings, String> {
        let runtime_text = read_optional(&self.runtime_config).map_err(|e| e.to_string())?;
        let runtime: DocumentMut = runtime_text
            .parse()
            .map_err(|e| format!("{} is not valid TOML: {e}", self.runtime_config.display()))?;

        let launcher = self.load_launcher_file()?;
        let default_folder = self.default_saves_folder();
        let saves_folder = launcher.saves_folder.clone().map(PathBuf::from).unwrap_or_else(|| default_folder.clone());
        let saves_in_documents = cfg!(target_os = "macos") && saves_folder == crate::saves::documents_folder();

        Ok(Settings {
            game_folder: get_string(&runtime, KEY_GAME_DATA_ROOT),
            user_name: get_string(&runtime, KEY_USER_NAME),
            fullscreen: runtime
                .get(KEY_FULLSCREEN)
                .and_then(Item::as_bool)
                .unwrap_or(true),
            graphics: GraphicsValues {
                render_resolution: get_string(&runtime, KEY_RENDER_RESOLUTION).or_else(|| {
                    get_integer(&runtime, KEY_SCALE_X)
                        .and_then(|scale| legacy_render_resolution(launcher.resolution_auto, scale))
                }),
            },
            ui_language: launcher.ui_language,
            game_language: launcher.game_language,
            game_language_chosen: launcher.game_language_chosen,
            achievements_view: launcher.achievements_view,
            seen_release_notes: launcher.seen_release_notes,
            gpu: launcher.gpu,
            saves_folder: saves_folder.to_string_lossy().into_owned(),
            saves_default_folder: default_folder.to_string_lossy().into_owned(),
            saves_in_documents,
            minimize_while_playing: launcher.minimize_while_playing,
            prepare_shaders: launcher.prepare_shaders,
            account: launcher.account,
            testing_builds: launcher.testing_builds,
            tester: launcher.tester,
            overlay_key: overlay_key(get_string(&runtime, KEY_OVERLAY_KEY).as_deref()).to_string(),
        })
    }

    /// Writes `render_resolution` to `azura.toml` when only an older launcher's scale is there, so
    /// the game starts at the resolution chosen before the Video menu had it. Called before every
    /// launch; a file that already has the key, or none to carry over, is left untouched.
    pub fn migrate_render_resolution(&self) -> Result<(), String> {
        let runtime_text = read_optional(&self.runtime_config).map_err(|e| e.to_string())?;
        let runtime: DocumentMut = runtime_text
            .parse()
            .map_err(|e| format!("{} is not valid TOML: {e}", self.runtime_config.display()))?;
        if runtime.contains_key(KEY_RENDER_RESOLUTION) || !runtime.contains_key(KEY_SCALE_X) {
            return Ok(());
        }
        let settings = self.load()?;
        self.save(&settings)
    }

    /// Saves the settings. `azura.toml` is re-read first and only the launcher's keys change, so
    /// what the in-game menu wrote in the meantime is kept.
    pub fn save(&self, settings: &Settings) -> Result<(), String> {
        let runtime_text = read_optional(&self.runtime_config).map_err(|e| e.to_string())?;
        // A new file gets the header prepended on write: a document holding only comments keeps
        // them as trailing text, so parsing the header first would put it after the keys.
        let is_new = runtime_text.trim().is_empty();
        let mut runtime: DocumentMut = runtime_text
            .parse()
            .map_err(|e| format!("{} is not valid TOML: {e}", self.runtime_config.display()))?;

        let graphics = &settings.graphics;
        runtime[KEY_GPU_PLUGIN] = value(GPU_PLUGIN);
        runtime[KEY_FULLSCREEN] = value(settings.fullscreen);
        set_or_remove(&mut runtime, KEY_GAME_DATA_ROOT, settings.game_folder.as_deref().map(value));
        set_or_remove(
            &mut runtime,
            KEY_USER_NAME,
            settings
                .user_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(value),
        );
        set_or_remove(
            &mut runtime,
            KEY_USER_LANGUAGE,
            settings.game_language.as_deref().and_then(console_language).map(value),
        );
        set_or_remove(
            &mut runtime,
            KEY_USER_COUNTRY,
            settings.game_language.as_deref().and_then(console_country).map(value),
        );
        set_or_remove(
            &mut runtime,
            KEY_RENDER_RESOLUTION,
            graphics.render_resolution.as_deref().map(value),
        );
        if let Some(mode) = network_mode(settings.account.as_deref()) {
            runtime[KEY_NETWORK_MODE] = value(mode);
        }
        runtime[KEY_OVERLAY_KEY] = value(overlay_key(Some(&settings.overlay_key)));
        for key in LEGACY_KEYS {
            runtime.remove(key);
        }
        let runtime_out = if is_new {
            format!("{RUNTIME_CONFIG_HEADER}\n{runtime}")
        } else {
            runtime.to_string()
        };
        write_atomically(&self.runtime_config, &runtime_out).map_err(|e| e.to_string())?;

        let stored = self.load_launcher_file()?;
        let account = settings.account.clone().filter(|account| account == ACCOUNT_ALBORIA || account == ACCOUNT_LOCAL);
        // Leaving the Alboria account forgets its tester flag: the next account says its own.
        let tester = stored.tester && account.as_deref() == Some(ACCOUNT_ALBORIA);
        // Playing without an account forgets whose save was played.
        let account_id = stored.account_id.filter(|_| account.as_deref() != Some(ACCOUNT_LOCAL));
        let launcher = LauncherFile {
            resolution_auto: true,
            ui_language: settings.ui_language.clone(),
            game_language: settings.game_language.clone(),
            game_language_chosen: settings.game_language_chosen,
            achievements_view: settings.achievements_view.clone(),
            seen_release_notes: settings.seen_release_notes.clone(),
            gpu: settings.gpu.clone(),
            saves_folder: stored.saves_folder,
            saves_documents_move_done: stored.saves_documents_move_done,
            minimize_while_playing: settings.minimize_while_playing,
            prepare_shaders: settings.prepare_shaders,
            account,
            account_id,
            progress_told: stored.progress_told,
            terms_shown: stored.terms_shown,
            privacy_shown: stored.privacy_shown,
            texts_to_learn: stored.texts_to_learn,
            testing_builds: settings.testing_builds,
            tester,
        };
        self.save_launcher_file(&launcher)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempFolder;

    /// Creates an empty folder for one test, removed when the test ends.
    fn temp_folder(name: &str) -> TempFolder {
        TempFolder::new(name)
    }

    fn sample_settings() -> Settings {
        Settings {
            game_folder: Some("/Games/Gears of War 3".into()),
            user_name: Some("Marcus".into()),
            fullscreen: true,
            graphics: GraphicsValues {
                render_resolution: Some("2560x1440".into()),
            },
            ui_language: "es".into(),
            game_language: Some("ESN".into()),
            game_language_chosen: true,
            achievements_view: "badges".into(),
            seen_release_notes: Some("0.1.0".into()),
            gpu: Some("0123456789abcdef0123456789abcdef".into()),
            saves_folder: "/Saves".into(),
            saves_default_folder: "/Saves".into(),
            saves_in_documents: false,
            minimize_while_playing: false,
            prepare_shaders: false,
            account: Some(ACCOUNT_ALBORIA.into()),
            overlay_key: "F2".into(),
            testing_builds: true,
            tester: false,
        }
    }

    #[test]
    fn the_overlay_key_is_written_and_only_a_free_key_is_kept() {
        let dir = temp_folder("overlay-key");
        let paths = SettingsPaths::new(&dir);
        let mut settings = sample_settings();
        paths.save(&settings).unwrap();
        assert!(fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap().contains("bind_alboria_overlay = \"F2\""));
        assert_eq!(paths.load().unwrap().overlay_key, "F2");
        // F4 opens the runtime's settings: the overlay falls back to F1.
        settings.overlay_key = "F4".into();
        paths.save(&settings).unwrap();
        assert_eq!(paths.load().unwrap().overlay_key, "F1");
    }

    #[test]
    fn missing_files_load_as_defaults() {
        let dir = temp_folder("defaults");
        let settings = SettingsPaths::new(&dir).load().unwrap();
        assert_eq!(settings.game_folder, None);
        assert_eq!(settings.user_name, None);
        assert!(settings.fullscreen);
        assert_eq!(settings.graphics, GraphicsValues::default());
        assert_eq!(settings.ui_language, "auto");
        assert_eq!(settings.achievements_view, "list");
        assert_eq!(settings.gpu, None);
        assert!(settings.prepare_shaders);
        // No account chosen yet: the welcome screen asks.
        assert_eq!(settings.account, None);
    }

    #[test]
    fn the_account_that_plays_is_kept_until_the_player_leaves_it() {
        let dir = temp_folder("account-id");
        let paths = SettingsPaths::new(&dir);
        let mut settings = sample_settings();
        assert_eq!(paths.playing_account().unwrap(), None);
        // The id arrives with the session, before the interface saves the choice.
        paths.set_account_id(Some(42)).unwrap();
        assert_eq!(paths.playing_account().unwrap(), None);
        paths.save(&settings).unwrap();
        assert_eq!(paths.playing_account().unwrap(), Some(42));
        paths.set_account_id(Some(77)).unwrap();
        paths.save(&settings).unwrap();
        assert_eq!(paths.playing_account().unwrap(), Some(77));

        // Saving the settings keeps who was told what is sent, each account on its own.
        assert!(!paths.progress_told(77).unwrap());
        paths.set_progress_told(77).unwrap();
        paths.save(&paths.load().unwrap()).unwrap();
        assert!(paths.progress_told(77).unwrap());
        assert!(!paths.progress_told(42).unwrap());

        // Having seen the terms is not having been told of the progress, nor the other way round.
        assert_eq!(paths.text_shown(Document::Privacy).unwrap(), None);
        let text = |document, version: &str| Text { document, version: version.into(), applies_from: version.into() };
        paths.set_texts_shown(&[text(Document::Terms, "2026-12-23"), text(Document::Privacy, "soon")]).unwrap();
        paths.set_texts_shown(&[text(Document::Terms, "2026-01-01")]).unwrap();
        paths.save(&paths.load().unwrap()).unwrap();
        assert_eq!(paths.text_shown(Document::Terms).unwrap().as_deref(), Some("2026-12-23"));
        assert_eq!(paths.text_shown(Document::Privacy).unwrap(), None);
        assert!(!paths.progress_told(42).unwrap());
        // A local account forgets it, and signing in again waits for the new id.
        settings.account = Some(ACCOUNT_LOCAL.into());
        paths.save(&settings).unwrap();
        settings.account = Some(ACCOUNT_ALBORIA.into());
        paths.save(&settings).unwrap();
        assert_eq!(paths.playing_account().unwrap(), None);
    }

    #[test]
    fn the_saves_folder_changes_only_through_set_saves_folder() {
        let dir = temp_folder("saves-folder");
        let paths = SettingsPaths::new(&dir);
        assert_eq!(paths.saves_folder().unwrap(), crate::saves::default_folder(&dir));
        assert_eq!(paths.chosen_saves_folder().unwrap(), None);

        paths.set_saves_folder(Path::new("/Volumes/Backup/Gears")).unwrap();
        let mut settings = sample_settings();
        settings.saves_folder = "/somewhere/else".into();
        paths.save(&settings).unwrap();
        assert_eq!(paths.saves_folder().unwrap(), PathBuf::from("/Volumes/Backup/Gears"));
        assert_eq!(paths.load().unwrap().saves_folder, "/Volumes/Backup/Gears");
    }

    #[test]
    fn the_documents_move_is_recorded_with_the_folder_kept() {
        let dir = temp_folder("documents-move");
        let paths = SettingsPaths::new(&dir);
        assert!(!paths.documents_move_done().unwrap());

        paths.record_documents_move(Some(Path::new("/Users/p/Documents/Games Saves/Gears3-Azura"))).unwrap();
        assert!(paths.documents_move_done().unwrap());
        assert_eq!(paths.saves_folder().unwrap(), PathBuf::from("/Users/p/Documents/Games Saves/Gears3-Azura"));
        // Saving the settings from the interface keeps the record.
        paths.save(&sample_settings()).unwrap();
        assert!(paths.documents_move_done().unwrap());
    }

    #[test]
    fn the_saves_are_in_documents_only_on_macos_when_kept_there() {
        let dir = temp_folder("in-documents");
        let paths = SettingsPaths::new(&dir);
        assert!(!paths.load().unwrap().saves_in_documents);
        paths.set_saves_folder(&crate::saves::documents_folder()).unwrap();
        assert_eq!(paths.load().unwrap().saves_in_documents, cfg!(target_os = "macos"));
    }

    #[test]
    fn settings_without_a_saves_folder_still_deserialize() {
        // The interface may send its settings without the saves folder; they must still save.
        let json = r#"{"gameFolder":"/Games/Gears of War 3","userName":"Marcus","fullscreen":false,
            "graphics":{},"uiLanguage":"auto","gameLanguage":null,
            "gameLanguageChosen":false}"#;
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.game_folder.as_deref(), Some("/Games/Gears of War 3"));
        assert_eq!(settings.achievements_view, "list");
    }

    #[test]
    fn saved_settings_load_back_unchanged() {
        let dir = temp_folder("roundtrip");
        let paths = SettingsPaths::new(&dir);
        paths.save(&sample_settings()).unwrap();
        // The saves folders are read-only: they load as the stored and default ones.
        let default = paths.default_saves_folder().to_string_lossy().into_owned();
        let expected = Settings { saves_folder: default.clone(), saves_default_folder: default, ..sample_settings() };
        assert_eq!(paths.load().unwrap(), expected);
    }

    #[test]
    fn writes_the_runtime_setting_names() {
        let dir = temp_folder("names");
        SettingsPaths::new(&dir).save(&sample_settings()).unwrap();
        let text = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
        for line in [
            "gpu_plugin = \"xenos\"",
            "user_name = \"Marcus\"",
            "fullscreen = true",
            "game_data_root = \"/Games/Gears of War 3\"",
            "user_language = 5",
            "user_country = 31",
            "render_resolution = \"2560x1440\"",
        ] {
            assert!(text.contains(line), "missing `{line}` in:\n{text}");
        }
        // Set in the game's Options menu, not by the launcher.
        assert!(!text.contains("anisotropic_override"));
        assert!(!text.contains("present_effect"));
    }

    #[test]
    fn a_new_runtime_config_starts_with_its_header() {
        let dir = temp_folder("header");
        SettingsPaths::new(&dir).save(&sample_settings()).unwrap();
        let text = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
        assert!(text.starts_with(RUNTIME_CONFIG_HEADER), "header not first in:\n{text}");
    }

    #[test]
    fn keeps_keys_and_comments_written_by_others() {
        let dir = temp_folder("merge");
        let config = dir.join(RUNTIME_CONFIG);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "# Set from the F4 menu.\nvsync = false\n").unwrap();

        SettingsPaths::new(&dir).save(&sample_settings()).unwrap();
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.contains("# Set from the F4 menu."));
        assert!(text.contains("vsync = false"));
    }

    #[test]
    fn the_runtime_sets_the_scale_and_texture_memory_itself() {
        let dir = temp_folder("legacy-keys");
        let config = dir.join(RUNTIME_CONFIG);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            "draw_resolution_scale_x = 2\ndraw_resolution_scale_y = 2\n\
             texture_cache_memory_limit_soft = 768\ntexture_cache_memory_limit_hard = 1536\n",
        )
        .unwrap();

        SettingsPaths::new(&dir).save(&sample_settings()).unwrap();
        let text = fs::read_to_string(&config).unwrap();
        for key in LEGACY_KEYS {
            assert!(!text.contains(key), "`{key}` left in:\n{text}");
        }
    }

    #[test]
    fn an_older_launchers_resolution_carries_over() {
        let dir = temp_folder("migrate");
        let config = dir.join(RUNTIME_CONFIG);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        let paths = SettingsPaths::new(&dir);

        // A chosen scale becomes its size.
        fs::write(&config, "draw_resolution_scale_x = 3\ndraw_resolution_scale_y = 3\n").unwrap();
        fs::write(dir.join(LAUNCHER_CONFIG), "resolution_auto = false\n").unwrap();
        paths.migrate_render_resolution().unwrap();
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.contains("render_resolution = \"3840x2160\""), "in:\n{text}");
        // Its launcher.toml says nothing of preparing the shaders, which means yes.
        assert!(paths.load().unwrap().prepare_shaders);
        assert!(!text.contains("draw_resolution_scale_x"));

        // Automatic (the scale it resolved to was written too) stays automatic.
        fs::write(&config, "draw_resolution_scale_x = 1\n").unwrap();
        fs::write(dir.join(LAUNCHER_CONFIG), "resolution_auto = true\n").unwrap();
        paths.migrate_render_resolution().unwrap();
        assert!(fs::read_to_string(&config).unwrap().contains("render_resolution = \"auto\""));

        // A resolution chosen in the game is never replaced.
        fs::write(&config, "render_resolution = \"1280x720\"\ndraw_resolution_scale_x = 2\n").unwrap();
        paths.migrate_render_resolution().unwrap();
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.contains("render_resolution = \"1280x720\""));
        assert!(text.contains("draw_resolution_scale_x = 2"));
    }

    #[test]
    fn settings_chosen_in_the_game_survive_a_save() {
        let dir = temp_folder("in-game");
        let config = dir.join(RUNTIME_CONFIG);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            "swap_post_effect = \"fxaa_extreme\"\nmotion_blur = false\nmnk_sensitivity = 1.50\n\
             anisotropic_override = 1\npresent_effect = \"cas\"\n",
        )
        .unwrap();

        SettingsPaths::new(&dir).save(&sample_settings()).unwrap();
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.contains("swap_post_effect = \"fxaa_extreme\""));
        assert!(text.contains("motion_blur = false"));
        assert!(text.contains("mnk_sensitivity = 1.50"));
        assert!(text.contains("anisotropic_override = 1"));
        assert!(text.contains("present_effect = \"cas\""));
    }

    #[test]
    fn unset_values_remove_their_keys() {
        let dir = temp_folder("remove");
        let paths = SettingsPaths::new(&dir);
        paths.save(&sample_settings()).unwrap();
        let mut cleared = sample_settings();
        cleared.game_folder = None;
        cleared.user_name = None;
        paths.save(&cleared).unwrap();
        let text = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
        assert!(!text.contains("game_data_root"));
        assert!(!text.contains("user_name"));
    }

    #[test]
    fn values_of_the_wrong_type_load_as_missing() {
        let dir = temp_folder("types");
        let config = dir.join(RUNTIME_CONFIG);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "render_resolution = 2\nfullscreen = 1\n").unwrap();
        let settings = SettingsPaths::new(&dir).load().unwrap();
        assert_eq!(settings.graphics.render_resolution, None);
        assert!(settings.fullscreen);
    }

    #[test]
    fn invalid_runtime_config_is_reported_not_overwritten() {
        let dir = temp_folder("invalid");
        let config = dir.join(RUNTIME_CONFIG);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "this is = = not toml").unwrap();
        let paths = SettingsPaths::new(&dir);
        assert!(paths.load().is_err());
        assert!(paths.save(&sample_settings()).is_err());
        assert_eq!(fs::read_to_string(&config).unwrap(), "this is = = not toml");
    }

    #[test]
    fn the_country_follows_the_game_language() {
        let dir = temp_folder("country");
        let paths = SettingsPaths::new(&dir);
        let mut settings = sample_settings();
        let country = |dir: &Path| {
            let text = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
            text.lines().find(|line| line.starts_with("user_country")).map(str::to_owned)
        };
        paths.save(&settings).unwrap();
        assert_eq!(country(&dir).as_deref(), Some("user_country = 31"));
        settings.game_language = Some("FRA".into());
        paths.save(&settings).unwrap();
        assert_eq!(country(&dir).as_deref(), Some("user_country = 34"));
        // English keeps the SDK's default (the United States): no country is written.
        settings.game_language = Some("INT".into());
        paths.save(&settings).unwrap();
        assert_eq!(country(&dir), None);
        // Czech and Hungarian are English on the console, with their country.
        let language = |dir: &Path| {
            let text = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
            text.lines().find(|line| line.starts_with("user_language")).map(str::to_owned)
        };
        settings.game_language = Some("CZE".into());
        paths.save(&settings).unwrap();
        assert_eq!(language(&dir).as_deref(), Some("user_language = 1"));
        assert_eq!(country(&dir).as_deref(), Some("user_country = 23"));
        settings.game_language = Some("HUN".into());
        paths.save(&settings).unwrap();
        assert_eq!(country(&dir).as_deref(), Some("user_country = 42"));
    }

    #[test]
    fn the_account_choice_sets_the_network_mode() {
        let dir = temp_folder("account");
        let paths = SettingsPaths::new(&dir);
        let mut settings = sample_settings();
        paths.save(&settings).unwrap();
        let runtime = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
        assert!(runtime.contains("network_mode = \"online\""));
        assert_eq!(paths.load().unwrap().account.as_deref(), Some(ACCOUNT_ALBORIA));

        settings.account = Some(ACCOUNT_LOCAL.into());
        paths.save(&settings).unwrap();
        let runtime = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
        assert!(runtime.contains("network_mode = \"system_link\""));

        // No choice (or an unknown one) leaves the key as it is and stores nothing.
        settings.account = Some("other".into());
        paths.save(&settings).unwrap();
        let runtime = fs::read_to_string(dir.join(RUNTIME_CONFIG)).unwrap();
        assert!(runtime.contains("network_mode = \"system_link\""));
        assert_eq!(paths.load().unwrap().account, None);
    }

    #[test]
    fn the_tester_flag_changes_only_through_set_tester() {
        let dir = temp_folder("tester");
        let paths = SettingsPaths::new(&dir);
        let mut settings = sample_settings();
        paths.save(&settings).unwrap();
        assert!(!paths.load().unwrap().tester);

        paths.set_tester(true).unwrap();
        assert!(paths.load().unwrap().tester);
        // The interface cannot set it, nor clear it, by saving.
        settings.tester = false;
        paths.save(&settings).unwrap();
        assert!(paths.load().unwrap().tester);
        paths.set_tester(false).unwrap();
        settings.tester = true;
        paths.save(&settings).unwrap();
        assert!(!paths.load().unwrap().tester);
    }

    #[test]
    fn leaving_the_alboria_account_forgets_the_tester_flag() {
        let dir = temp_folder("tester-leave");
        let paths = SettingsPaths::new(&dir);
        let mut settings = sample_settings();
        paths.save(&settings).unwrap();
        paths.set_tester(true).unwrap();
        settings.account = None;
        paths.save(&settings).unwrap();
        assert!(!paths.load().unwrap().tester);
    }

    #[test]
    fn the_testing_channel_needs_the_setting_and_a_tester_account() {
        let dir = temp_folder("testing-channel");
        let paths = SettingsPaths::new(&dir);
        // Nothing stored: the release channel, and Testing builds off.
        assert!(!paths.testing_channel().unwrap());
        assert!(!paths.load().unwrap().testing_builds);

        let mut settings = sample_settings();
        settings.testing_builds = true;
        paths.save(&settings).unwrap();
        assert!(!paths.testing_channel().unwrap(), "not a tester");
        paths.set_tester(true).unwrap();
        assert!(paths.testing_channel().unwrap());
        settings.testing_builds = false;
        paths.save(&settings).unwrap();
        assert!(!paths.testing_channel().unwrap(), "Testing builds off");
        // A local account is never on the testing channel.
        settings.testing_builds = true;
        settings.account = Some(ACCOUNT_LOCAL.into());
        paths.save(&settings).unwrap();
        assert!(!paths.testing_channel().unwrap());
    }

    #[test]
    fn a_file_from_before_the_testing_channel_loads_on_the_release_channel() {
        let dir = temp_folder("testing-old-file");
        fs::write(dir.join(LAUNCHER_CONFIG), "ui_language = \"es\"\naccount = \"alboria\"\n").unwrap();
        let paths = SettingsPaths::new(&dir);
        let settings = paths.load().unwrap();
        assert!(!settings.testing_builds && !settings.tester);
        assert!(!paths.testing_channel().unwrap());
    }

    #[test]
    fn a_new_installation_takes_the_first_texts_for_known() {
        let text = |document, version: &str| Text { document, version: version.into(), applies_from: version.into() };
        let first = || vec![text(Document::Terms, "2026-12-23"), text(Document::Privacy, "2026-12-23")];
        let dir = TempFolder::new("texts-new");
        let paths = SettingsPaths::new(&dir);
        paths.note_first_start().unwrap();
        // A service that names none, or one of them, leaves the rest for later.
        assert_eq!(paths.changed_texts(Vec::new()).unwrap(), []);
        assert_eq!(paths.changed_texts(vec![text(Document::Terms, "2026-12-23")]).unwrap(), []);
        paths.note_first_start().unwrap();
        assert_eq!(paths.changed_texts(first()).unwrap(), []);
        let newer = vec![text(Document::Terms, "2026-12-23"), text(Document::Privacy, "2027-01-02")];
        assert_eq!(paths.changed_texts(newer.clone()).unwrap(), newer[1..]);
        // One that was here before is told of those in force.
        let dir = TempFolder::new("texts-updated");
        let paths = SettingsPaths::new(&dir);
        paths.set_tester(true).unwrap();
        paths.note_first_start().unwrap();
        assert_eq!(paths.changed_texts(first()).unwrap(), first());
    }
}
