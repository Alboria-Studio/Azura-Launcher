//! Downloadable content: installing the player's own packages and starting RAAM's Shadow.
//!
//! A package (an Xbox 360 LIVE file, as the console downloaded it) is installed by the runtime
//! itself (`azura --install_content=<package>`, `runtime/src/dlc/content_install.cpp`): it checks
//! that the package is downloadable content of Gears of War 3 and extracts it into the saves folder,
//! as `0000000000000000/4D5308AB/00000002/<package>/`, where the game finds it on start-up.
//!
//! RAAM's Shadow, the campaign add-on, also needs classes that only the game's Title Update has.
//! Azura declares them in a script patch of its own (see `alboria-notes:azura/raams-shadow-dlc.md`), which holds
//! the object indices of the player's GearGame package, so it is made here, from the player's game
//! files, by the runtime (`azura --make_dlc_patch=<folder>`,
//! `runtime/src/dlc/raams_shadow_patch.h`), into `<runtime>/dlc/script-patch/`. Its
//! `dlc_patch.json` names the GearGame.xxx it was made from (by SHA-256) and the runtime that made
//! it, and the patch is made again when either changes; a runtime update replaces the runtime
//! folder, so a new runtime always makes its own. The launcher makes it after installing the
//! add-on, and before starting the game when it is missing. With the add-on installed and the patch
//! made, the game starts with the patch as its update volume and with the campaign menu's DLC
//! option enabled.
//!
//! The map packs' multiplayer characters need part of that patch too: some of their characters are
//! values of the game's character enums that only the Title Update has (Fenix Rising's Recruit
//! Clayton Carmine), and without them choosing one gives the player Marcus. So the patch is also
//! made, before starting the game, for a player with packs but without RAAM's Shadow: the runtime
//! decides from the installed packages which patch they need (`PatchKind`), and a patch with the
//! character enums alone is the update volume then, without the DLC option.
//!
//! The multiplayer map packs (Horde Command Pack, Fenix Rising, Forces of Nature and the Versus
//! Booster Pack) are recognised by their package's header, before anything is installed: its title
//! ID and content type must be Gears of War 3's downloadable content, and its content ID names the
//! pack. The folder the runtime makes for a pack is recorded in `dlc-packages.json` beside the
//! saves, so the pack is listed and can be removed again by deleting only that folder.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where the game keeps downloadable content in the saves folder: no profile (all zeros), the
/// game's title ID, Marketplace content (type 2).
const CONTENT_DIR: [&str; 3] = ["0000000000000000", "4D5308AB", "00000002"];

/// Azura's script patch, made in the runtime folder (RAAM's Shadow's whole, or the multiplayer
/// characters' alone: `PatchKind`).
const SCRIPT_PATCH: &str = "dlc/script-patch";

/// The patch file the game reads from its update volume.
const PATCH_FILE: &str = "GearGame/Patches/ScriptPatch_GearGame.bin";

/// What the patch was made from, beside it.
const PATCH_MANIFEST: &str = "dlc_patch.json";

/// A file only RAAM's Shadow has: its first chapter's level.
const RAAMS_SHADOW_MARKER: &str = "GearGame/CookedXbox360/SP_Bank_P.xxx";

/// Each pack's own achievements: their IDs in its package's achievement database (`spa.bin`), which
/// also holds the game's (1 to 50) and those of every pack released before it. As the runtime
/// registers them (`runtime/src/dlc/dlc_achievements.h`). The Versus Booster Pack has none.
pub const PACK_ACHIEVEMENTS: [(&str, std::ops::RangeInclusive<u32>); 4] = [
    ("hordeCommandPack", 51..=55),
    ("raamsShadow", 56..=65),
    ("fenixRising", 66..=72),
    ("forcesOfNature", 73..=82),
];

/// Installing a package takes a few seconds (it extracts about 2 GB); a runtime still running
/// after this has gone wrong.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

/// Making the patch takes a couple of seconds (it decompresses the GearGame and Engine packages).
const PATCH_TIMEOUT: Duration = Duration::from_secs(120);

/// Gears of War 3's downloadable content, in the order the Installation view lists it (by the key of
/// its name in the interface's texts): the campaign add-on, then the multiplayer packs.
pub const CATALOG: [&str; 5] = ["raamsShadow", "hordeCommandPack", "fenixRising", "forcesOfNature", "versusBooster"];

/// Where a downloadable content of the catalogue stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DlcStatus {
    /// Installed and ready to play.
    Ready,
    NotInstalled,
    /// Installed; made ready once the runtime is updated (an older one cannot make the patch).
    NeedsRuntime,
    /// Installed, but its patch could not be made from these game files.
    Unsupported,
    /// A multiplayer pack that is installed. Its maps are listed by the game itself.
    Installed,
}

/// A downloadable content of the catalogue and where it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DlcEntry {
    pub id: &'static str,
    pub status: DlcStatus,
    /// Why the patch could not be made, for an `Unsupported` entry whose patch failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The downloadable content installed in the saves folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DlcState {
    /// The catalogue, in order.
    pub entries: Vec<DlcEntry>,
    /// Installed packages the catalogue does not identify.
    pub other_packages: usize,
    /// Folder names of the installed packages.
    pub packages: Vec<String>,
    /// RAAM's Shadow is installed.
    pub raams_shadow: bool,
    /// RAAM's Shadow can be played: it is installed, and its patch is made for these game files.
    pub raams_shadow_playable: bool,
}

/// The multiplayer map packs and the content ID (lowercase hex) in their package's header, which
/// Microsoft gave each piece of content.
const MAP_PACKS: [(&str, &str); 4] = [
    ("hordeCommandPack", "a88137aa80ac7cc1560e7f1e820c090c21509a83"),
    ("fenixRising", "34585bdddf18cf96034199dc9145a0f3e5a099a5"),
    ("forcesOfNature", "60db9e7e25775023069d0847a251f91c6ae031db"),
    ("versusBooster", "85f354e7ea1059d615958a024b01349eed30b6c3"),
];

/// Where the packages' header (the first bytes of the file, laid out as the console's content
/// metadata) keeps what identifies a package.
const HEADER_LEN: usize = 0x364;
const CONTENT_ID_OFFSET: usize = 0x32C;
const CONTENT_ID_LEN: usize = 20;
const CONTENT_TYPE_OFFSET: usize = 0x344;
const TITLE_ID_OFFSET: usize = 0x360;

/// Content type of Marketplace content, and Gears of War 3's title ID.
const MARKETPLACE_CONTENT: u32 = 0x2;
const GEARS_OF_WAR_3: u32 = 0x4D5308AB;

/// Beside the saves: the folder each installed map pack was installed into, by the pack's key.
const PACKS_REGISTRY: &str = "dlc-packages.json";

/// Which script patch the runtime made for the installed packages (its JSON answer's `kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchKind {
    /// RAAM's Shadow's whole patch: the add-on is installed.
    RaamsShadow,
    /// The character enums alone: the packs name characters only the Title Update has.
    Characters,
    /// No installed package needs a patch, and none was written.
    None,
}

/// What the runtime prints after installing a package or making the patch.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct ToolReport {
    ok: bool,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    error: String,
    /// The patch made; a runtime from before the kinds does not say (it always made RAAM's Shadow's).
    #[serde(default)]
    kind: Option<PatchKind>,
}

/// What `dlc_patch.json` records: the GearGame.xxx the patch was made from (see
/// `game_files_identity`), the runtime that made it (its executable's size and modification
/// time), the packages installed then (their folders' names), as installing or removing a package
/// can change which patch is needed, and the patch made for them. A manifest from before it recorded
/// the packages or the kind is made again.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PatchManifest {
    #[serde(rename = "GearGame.xxx")]
    gear_game: String,
    runtime: String,
    #[serde(default)]
    packages: Vec<String>,
    #[serde(default)]
    kind: Option<PatchKind>,
}

fn content_dir(saves: &Path) -> PathBuf {
    CONTENT_DIR.iter().fold(saves.to_path_buf(), |path, part| path.join(part))
}

/// The installed packages' folders.
fn installed_packages(saves: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(content_dir(saves)) else {
        return Vec::new();
    };
    let mut packages: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    packages.sort();
    packages
}

/// The installed RAAM's Shadow package, if any.
fn raams_shadow(saves: &Path) -> Option<PathBuf> {
    installed_packages(saves).into_iter().find(|package| package.join(RAAMS_SHADOW_MARKER).is_file())
}

/// Each installed pack with an achievement database: its key, its `spa.bin` and its own IDs
/// (`PACK_ACHIEVEMENTS`).
pub fn installed_pack_achievements(saves: &Path) -> Vec<(&'static str, PathBuf, std::ops::RangeInclusive<u32>)> {
    PACK_ACHIEVEMENTS
        .iter()
        .filter_map(|(pack, ids)| {
            let folder = if *pack == "raamsShadow" { raams_shadow(saves) } else { pack_folder(saves, pack) }?;
            let spa = folder.join("spa.bin");
            spa.is_file().then(|| (*pack, spa, ids.clone()))
        })
        .collect()
}

/// Hex SHA-256 of a file.
fn sha256(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Identifies the game files a patch is made from. A game folder: the SHA-256 of its GearGame.xxx.
/// A disc image (.iso), which the runtime reads in place: the image's size and modification time,
/// as hashing the whole image (7 to 8 GB) every time the launcher checks the patch would take too
/// long, and its GearGame.xxx is not a file of its own.
fn game_files_identity(game: &Path) -> Option<String> {
    if game.is_file() {
        let image = fs::metadata(game).ok()?;
        let modified = image.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        return Some(format!("disc image {}:{modified}", image.len()));
    }
    sha256(&game.join("GearGame").join("CookedXbox360").join("GearGame.xxx")).ok()
}

/// What the patch for these game files, made by this runtime, records; `None` when the game files
/// or the runtime executable cannot be read.
fn expected_manifest(runtime: &Path, game: &Path, saves: &Path) -> Option<PatchManifest> {
    let gear_game = game_files_identity(game)?;
    let executable = fs::metadata(crate::runtime::executable_path(runtime)).ok()?;
    let modified = executable.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let packages = installed_packages(saves)
        .iter()
        .filter_map(|package| package.file_name().map(|name| name.to_string_lossy().into_owned()))
        .collect();
    Some(PatchManifest { gear_game, runtime: format!("{}:{modified}", executable.len()), packages, kind: None })
}

/// The patch in the runtime folder, when it was made for these game files, this runtime and these
/// packages (`expected`, whose kind is not known yet), and its file is there unless it is none.
fn ready_patch(runtime: &Path, expected: &PatchManifest) -> Option<PatchKind> {
    let folder = runtime.join(SCRIPT_PATCH);
    let manifest: PatchManifest = serde_json::from_str(&fs::read_to_string(folder.join(PATCH_MANIFEST)).ok()?).ok()?;
    let kind = manifest.kind?;
    let same = manifest.gear_game == expected.gear_game
        && manifest.runtime == expected.runtime
        && manifest.packages == expected.packages;
    (same && (kind == PatchKind::None || folder.join(PATCH_FILE).is_file())).then_some(kind)
}

/// Runs the runtime for a one-off task with `arguments` and reads the JSON line it prints.
fn run_tool(runtime: &Path, arguments: &[String], timeout: Duration) -> Result<ToolReport, String> {
    let executable = crate::runtime::executable_path(runtime);
    if !executable.is_file() {
        return Err("the runtime is not installed".into());
    }
    let mut child = crate::host_env::use_host_env(&mut Command::new(&executable))
        .args(arguments)
        .current_dir(runtime)
        // As for the achievements export: no Dock icon on macOS for this background task.
        .env(crate::achievements::MAC_BACKGROUND_APP_HINT, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", executable.display()))?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the runtime did not finish".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut stdout = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut stdout);
    }
    let line = stdout.lines().rev().find(|line| line.starts_with('{')).unwrap_or("");
    // A runtime that ends without its answer (a crash) is told apart by how it ended.
    serde_json::from_str(line).map_err(|_| format!("the runtime ended without an answer ({status})"))
}

/// Makes the script patch the packages installed in `saves` need, for `game`, in the runtime
/// folder, unless the one there is already for these game files, this runtime and these packages,
/// and says which it is. The runtime decides it from the packages in `saves`.
///
/// One at a time: Play, the content's page and the preparation of the shaders may all ask for it, and
/// making it begins by emptying its folder. Whoever waited finds it made.
pub fn prepare_patch(runtime: &Path, game: &Path, saves: &Path) -> Result<PatchKind, String> {
    static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _making = MAKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut expected = expected_manifest(runtime, game, saves).ok_or("the game files or the runtime cannot be read")?;
    if let Some(kind) = ready_patch(runtime, &expected) {
        return Ok(kind);
    }
    let folder = runtime.join(SCRIPT_PATCH);
    let _ = fs::remove_dir_all(&folder);
    let report = run_tool(
        runtime,
        &[
            format!("--game_data_root={}", game.display()),
            format!("--user_data_root={}", saves.display()),
            format!("--make_dlc_patch={}", folder.display()),
        ],
        PATCH_TIMEOUT,
    )?;
    if !report.ok {
        return Err(report.error);
    }
    // An older runtime made RAAM's Shadow's whole patch, whatever was installed: it is used only for
    // the add-on.
    let kind = report.kind.unwrap_or(if raams_shadow(saves).is_some() { PatchKind::RaamsShadow } else { PatchKind::None });
    expected.kind = Some(kind);
    fs::create_dir_all(&folder).map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
    let manifest = serde_json::to_string_pretty(&expected).map_err(|e| e.to_string())?;
    fs::write(folder.join(PATCH_MANIFEST), manifest).map_err(|e| format!("cannot write the patch manifest: {e}"))?;
    Ok(kind)
}

/// The downloadable content state, for the interface.
///
/// Makes RAAM's Shadow's patch when the add-on is installed and the patch is missing or was made for
/// other game files or another runtime, unless the runtime is not `runtime_current` (an older one
/// does not know how to, and would start the game instead).
pub fn state(runtime: &Path, game: Option<&Path>, saves: &Path, runtime_current: bool) -> DlcState {
    let packages = installed_packages(saves);
    let raams_package = raams_shadow(saves);
    let mut raams_detail = None;
    let raams_status = match (&raams_package, game) {
        (None, _) => DlcStatus::NotInstalled,
        (Some(_), _) if !runtime_current => DlcStatus::NeedsRuntime,
        (Some(_), Some(game)) => match prepare_patch(runtime, game, saves) {
            Ok(PatchKind::RaamsShadow) => DlcStatus::Ready,
            Ok(_) => DlcStatus::Unsupported,
            Err(error) => {
                raams_detail = Some(error);
                DlcStatus::Unsupported
            }
        },
        (Some(_), None) => DlcStatus::Unsupported,
    };
    let pack_folders: Vec<(&str, PathBuf)> =
        MAP_PACKS.iter().filter_map(|&(id, _)| pack_folder(saves, id).map(|folder| (id, folder))).collect();
    let entries = CATALOG
        .iter()
        .map(|&id| DlcEntry {
            id,
            detail: if id == "raamsShadow" { raams_detail.clone() } else { None },
            status: if id == "raamsShadow" {
                raams_status
            } else if pack_folders.iter().any(|(pack, _)| *pack == id) {
                DlcStatus::Installed
            } else {
                DlcStatus::NotInstalled
            },
        })
        .collect();
    let recognised = |package: &PathBuf| {
        Some(package) == raams_package.as_ref() || pack_folders.iter().any(|(_, folder)| folder == package)
    };
    DlcState {
        entries,
        other_packages: packages.iter().filter(|p| !recognised(p)).count(),
        packages: packages.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect(),
        raams_shadow: raams_package.is_some(),
        raams_shadow_playable: raams_status == DlcStatus::Ready,
    }
}

/// Arguments that start the game with the script patch the installed packages need: the patch as the
/// update volume, and with RAAM's Shadow the campaign menu's DLC option. None when no package needs
/// one. Makes the patch first when needed.
///
/// A patch that cannot be made is an error when RAAM's Shadow is installed: the add-on's packages
/// need it to load, so the game would not start without it. With map packs alone the game starts
/// without it (their multiplayer characters then play as the first character), and the error is
/// only logged.
pub fn launch_arguments(runtime: &Path, game: Option<&Path>, saves: &Path) -> Result<Vec<String>, String> {
    let Some(game) = game else {
        return Ok(Vec::new());
    };
    if installed_packages(saves).is_empty() {
        return Ok(Vec::new());
    }
    let update = format!("--update_data_root={}", runtime.join(SCRIPT_PATCH).display());
    match prepare_patch(runtime, game, saves) {
        Ok(PatchKind::RaamsShadow) if raams_shadow(saves).is_some() => Ok(vec![update, "--dlc_campaign=true".into()]),
        Ok(PatchKind::Characters) => Ok(vec![update]),
        Ok(_) => Ok(Vec::new()),
        Err(error) if raams_shadow(saves).is_some() => {
            log::warn!("The downloadable content's script patch could not be made: {error}");
            Err(error)
        }
        Err(error) => {
            log::warn!("The map packs' script patch could not be made, starting without it: {error}");
            Ok(Vec::new())
        }
    }
}

/// The first bytes of an Xbox 360 content package: LIVE and PIRS for Microsoft's, CON for a
/// console's own.
const PACKAGE_MAGICS: [&[u8; 4]; 3] = [b"LIVE", b"PIRS", b"CON "];

/// Where a package shared as a .zip is extracted for the installation, in the saves folder (the
/// same disk the installed content goes to), removed afterwards.
const ZIP_EXTRACT_DIR: &str = ".dlc-from-zip";

fn is_zip(path: &Path) -> bool {
    let mut magic = [0u8; 4];
    fs::File::open(path).and_then(|mut file| file.read_exact(&mut magic)).is_ok() && &magic == b"PK\x03\x04"
}

/// Extracts the first Xbox 360 content package inside `archive` into `folder`, under its own file
/// name (the installed content keeps it), and returns its path.
fn extract_package_from_zip(archive: &Path, folder: &Path) -> Result<PathBuf, String> {
    let file = fs::File::open(archive).map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("the .zip cannot be read: {e}"))?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| format!("the .zip cannot be read: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let mut magic = [0u8; 4];
        if entry.read_exact(&mut magic).is_err() || !PACKAGE_MAGICS.contains(&&magic) {
            continue;
        }
        let name = Path::new(entry.name()).file_name().ok_or("a package in the .zip has no name")?.to_owned();
        fs::create_dir_all(folder).map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
        let path = folder.join(name);
        let mut out = fs::File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        out.write_all(&magic)
            .and_then(|()| io::copy(&mut entry, &mut out).map(|_| ()))
            .map_err(|e| format!("cannot extract the package from the .zip: {e}"))?;
        return Ok(path);
    }
    Err("the .zip has no Xbox 360 content package".into())
}

/// What a package is, from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Package {
    /// One of the multiplayer map packs, by its key in the catalogue.
    MapPack(&'static str),
    /// Other downloadable content of the game (RAAM's Shadow, skins, ...).
    Other,
}

/// Tells what `package` is from its header, without installing it. Refuses a file that is not an Xbox
/// 360 content package, one cut short, and content that is not Gears of War 3's downloadable content.
fn identify(package: &Path) -> Result<Package, String> {
    let mut header = Vec::with_capacity(HEADER_LEN);
    fs::File::open(package)
        .and_then(|file| file.take(HEADER_LEN as u64).read_to_end(&mut header))
        .map_err(|e| format!("cannot read {}: {e}", package.display()))?;
    if header.len() < 4 || !PACKAGE_MAGICS.iter().any(|magic| header[..4] == magic[..]) {
        return Err("it is not an Xbox 360 content package".into());
    }
    if header.len() < HEADER_LEN {
        return Err("the package is damaged: its header is cut short".into());
    }
    let word = |offset: usize| u32::from_be_bytes(header[offset..offset + 4].try_into().expect("four bytes"));
    if word(TITLE_ID_OFFSET) != GEARS_OF_WAR_3 {
        return Err("it is not content for Gears of War 3".into());
    }
    if word(CONTENT_TYPE_OFFSET) != MARKETPLACE_CONTENT {
        return Err("it is not downloadable content (a Marketplace package)".into());
    }
    let content_id: String =
        header[CONTENT_ID_OFFSET..CONTENT_ID_OFFSET + CONTENT_ID_LEN].iter().map(|b| format!("{b:02x}")).collect();
    Ok(MAP_PACKS.iter().find(|(_, id)| *id == content_id).map_or(Package::Other, |&(key, _)| Package::MapPack(key)))
}

fn load_registry(saves: &Path) -> BTreeMap<String, String> {
    fs::read(saves.join(PACKS_REGISTRY)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save_registry(saves: &Path, registry: &BTreeMap<String, String>) -> Result<(), String> {
    let json = serde_json::to_string_pretty(registry).map_err(|e| e.to_string())?;
    fs::write(saves.join(PACKS_REGISTRY), json).map_err(|e| format!("cannot write {PACKS_REGISTRY}: {e}"))
}

/// Remembers the folder a map pack was installed into.
fn record_pack(saves: &Path, id: &str, folder: &str) -> Result<(), String> {
    let mut registry = load_registry(saves);
    registry.insert(id.to_owned(), folder.to_owned());
    save_registry(saves, &registry)
}

/// The installed folder of a map pack: the one recorded when it was installed, or else one named
/// after the pack's content ID (how its package file is named when shared as the console had it).
fn pack_folder(saves: &Path, id: &str) -> Option<PathBuf> {
    let content = content_dir(saves);
    let recorded = load_registry(saves).get(id).filter(|name| is_plain_name(name)).map(|name| content.join(name));
    if let Some(folder) = recorded.filter(|folder| folder.is_dir()) {
        return Some(folder);
    }
    let (_, content_id) = MAP_PACKS.iter().find(|(key, _)| *key == id)?;
    installed_packages(saves).into_iter().find(|package| {
        package.file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with(content_id))
    })
}

/// A single folder or file name: no separators and no `..`, so joining it stays inside its parent.
fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(_)), None))
}

/// Removes an installed downloadable content of the catalogue: only the folder the runtime made for
/// its package, and its record.
pub fn remove(saves: &Path, id: &str) -> Result<(), String> {
    let folder = match id {
        "raamsShadow" => raams_shadow(saves),
        _ => pack_folder(saves, id),
    }
    .ok_or("it is not installed")?;
    fs::remove_dir_all(&folder).map_err(|e| format!("cannot remove {}: {e}", folder.display()))?;
    let mut registry = load_registry(saves);
    if registry.remove(id).is_some() {
        save_registry(saves, &registry)?;
    }
    Ok(())
}

/// Installs `package` into the saves folder with the runtime, and makes RAAM's Shadow's patch when
/// the package is that add-on. Returns the package's name. A .zip holding the package (as packages
/// are often shared) is extracted first.
pub fn install(runtime: &Path, game: &Path, saves: &Path, package: &Path) -> Result<String, String> {
    if !is_zip(package) {
        return install_package(runtime, game, saves, package);
    }
    let folder = saves.join(ZIP_EXTRACT_DIR);
    let _ = fs::remove_dir_all(&folder);
    let result = extract_package_from_zip(package, &folder)
        .and_then(|extracted| install_package(runtime, game, saves, &extracted));
    let _ = fs::remove_dir_all(&folder);
    result
}

fn install_package(runtime: &Path, game: &Path, saves: &Path, package: &Path) -> Result<String, String> {
    let kind = identify(package)?;
    let report = run_tool(
        runtime,
        &[
            format!("--game_data_root={}", game.display()),
            format!("--user_data_root={}", saves.display()),
            format!("--install_content={}", package.display()),
        ],
        INSTALL_TIMEOUT,
    )
    .map_err(|e| if e == "the runtime did not finish" { "the runtime did not finish the installation".into() } else { e })?;
    if !report.ok {
        return Err(report.error);
    }
    if let (Package::MapPack(id), Some(folder)) = (kind, package.file_name()) {
        record_pack(saves, id, &folder.to_string_lossy())?;
    }
    if raams_shadow(saves).is_some() {
        prepare_patch(runtime, game, saves)?;
    }
    Ok(report.display_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("azura-dlc-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_raams_shadow_by_its_first_level() {
        let saves = temp("find");
        let other = content_dir(&saves).join("AAAA");
        fs::create_dir_all(&other).unwrap();
        assert!(raams_shadow(&saves).is_none());
        let package = content_dir(&saves).join("BBBB");
        fs::create_dir_all(package.join("GearGame/CookedXbox360")).unwrap();
        fs::write(package.join(RAAMS_SHADOW_MARKER), b"").unwrap();
        assert_eq!(raams_shadow(&saves), Some(package));
        let _ = fs::remove_dir_all(&saves);
    }

    #[test]
    fn extracts_the_package_from_a_zip() {
        let root = temp("zip");
        let archive = root.join("pack.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        let options =
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("readme.txt", options).unwrap();
        writer.write_all(b"not a package").unwrap();
        writer.start_file("4D5308AB/00000002/ABCD", options).unwrap();
        writer.write_all(b"LIVE and the rest of the package").unwrap();
        writer.finish().unwrap();
        assert!(is_zip(&archive));
        let extracted = extract_package_from_zip(&archive, &root.join("out")).unwrap();
        assert_eq!(extracted.file_name().unwrap(), "ABCD");
        assert_eq!(fs::read(&extracted).unwrap(), b"LIVE and the rest of the package");
        let empty = root.join("empty.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&empty).unwrap());
        writer.start_file("readme.txt", options).unwrap();
        writer.write_all(b"not a package").unwrap();
        writer.finish().unwrap();
        assert!(extract_package_from_zip(&empty, &root.join("out2")).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn identifies_a_disc_image_by_its_size_and_date() {
        let root = temp("disc");
        let image = root.join("game.iso");
        fs::write(&image, b"an image of the disc").unwrap();
        let identity = game_files_identity(&image).unwrap();
        assert!(identity.starts_with("disc image 20:"), "{identity}");
        // A folder is identified by its GearGame.xxx, and has none here.
        assert!(game_files_identity(&root).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn asked_for_twice_at_once_the_patch_is_made_once() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp("twice");
        let (runtime, game, saves) = (root.join("runtime"), root.join("game"), root.join("saves"));
        fs::create_dir_all(content_dir(&saves).join("P")).unwrap();
        fs::create_dir_all(game.join("GearGame/CookedXbox360")).unwrap();
        fs::write(game.join("GearGame/CookedXbox360/GearGame.xxx"), b"disc").unwrap();
        fs::create_dir_all(&runtime).unwrap();
        let executable = crate::runtime::executable_path(&runtime);
        let script = format!(
            "#!/bin/sh\necho made >> times\nsleep 0.3\nmkdir -p {SCRIPT_PATCH}/GearGame/Patches\n\
             echo patch > {SCRIPT_PATCH}/{PATCH_FILE}\necho '{{\"ok\":true,\"kind\":\"characters\"}}'\n"
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| assert_eq!(prepare_patch(&runtime, &game, &saves), Ok(PatchKind::Characters)));
            }
        });
        assert_eq!(fs::read_to_string(runtime.join("times")).unwrap().lines().count(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn starts_the_patch_only_when_it_was_made_for_these_game_files_runtime_and_packages() {
        let root = temp("args");
        let (runtime, game, saves) = (root.join("runtime"), root.join("game"), root.join("saves"));
        let package = content_dir(&saves).join("P");
        fs::create_dir_all(package.join("GearGame/CookedXbox360")).unwrap();
        fs::write(package.join(RAAMS_SHADOW_MARKER), b"").unwrap();
        fs::create_dir_all(game.join("GearGame/CookedXbox360")).unwrap();
        fs::write(game.join("GearGame/CookedXbox360/GearGame.xxx"), b"disc").unwrap();
        // A runtime that cannot run: the patch can only be the one already made.
        fs::create_dir_all(&runtime).unwrap();
        fs::write(crate::runtime::executable_path(&runtime), b"not a program").unwrap();
        let folder = runtime.join(SCRIPT_PATCH);
        fs::create_dir_all(folder.join("GearGame/Patches")).unwrap();
        fs::write(folder.join(PATCH_FILE), b"patch").unwrap();
        let expected = expected_manifest(&runtime, &game, &saves).unwrap();
        assert_eq!(expected.packages, ["P"]);
        let other = PatchManifest {
            gear_game: "0000".into(),
            runtime: expected.runtime.clone(),
            packages: expected.packages.clone(),
            kind: Some(PatchKind::RaamsShadow),
        };
        fs::write(folder.join(PATCH_MANIFEST), serde_json::to_string(&other).unwrap()).unwrap();
        // RAAM's Shadow without its patch: the reason comes back, instead of a game that cannot start.
        let error = launch_arguments(&runtime, Some(&game), &saves).unwrap_err();
        assert!(error.starts_with("cannot run "), "{error}");
        let listed = state(&runtime, Some(&game), &saves, true);
        assert_eq!(listed.entries[0].status, DlcStatus::Unsupported);
        assert_eq!(listed.entries[0].detail.as_deref(), Some(error.as_str()));
        fs::create_dir_all(folder.join("GearGame/Patches")).unwrap();
        fs::write(folder.join(PATCH_FILE), b"patch").unwrap();
        let made = PatchManifest { kind: Some(PatchKind::RaamsShadow), ..expected };
        fs::write(folder.join(PATCH_MANIFEST), serde_json::to_string(&made).unwrap()).unwrap();
        let args = launch_arguments(&runtime, Some(&game), &saves).unwrap();
        assert_eq!(args.len(), 2);
        assert!(args[0].starts_with("--update_data_root="));
        assert_eq!(args[1], "--dlc_campaign=true");
        let listed = state(&runtime, Some(&game), &saves, true);
        assert!(listed.raams_shadow_playable);
        assert_eq!(listed.entries[0], DlcEntry { id: "raamsShadow", status: DlcStatus::Ready, detail: None });
        assert!(listed.entries[1..].iter().all(|entry| entry.status == DlcStatus::NotInstalled));
        assert_eq!(listed.other_packages, 0);
        // An older runtime is not asked to make the patch.
        assert_eq!(state(&runtime, Some(&game), &saves, false).entries[0].status, DlcStatus::NeedsRuntime);
        // Another package installed: the patch must be made again (for its multiplayer characters),
        // which this runtime cannot do.
        fs::create_dir_all(content_dir(&saves).join("Q")).unwrap();
        assert!(launch_arguments(&runtime, Some(&game), &saves).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn map_packs_without_raams_shadow_start_the_character_patch_alone() {
        let root = temp("characters");
        let (runtime, game, saves) = (root.join("runtime"), root.join("game"), root.join("saves"));
        fs::create_dir_all(content_dir(&saves).join("FenixRising")).unwrap();
        fs::create_dir_all(game.join("GearGame/CookedXbox360")).unwrap();
        fs::write(game.join("GearGame/CookedXbox360/GearGame.xxx"), b"disc").unwrap();
        // A runtime that cannot run: the patch can only be the one already made.
        fs::create_dir_all(&runtime).unwrap();
        fs::write(crate::runtime::executable_path(&runtime), b"not a program").unwrap();
        let folder = runtime.join(SCRIPT_PATCH);
        fs::create_dir_all(folder.join("GearGame/Patches")).unwrap();
        fs::write(folder.join(PATCH_FILE), b"patch").unwrap();
        let expected = expected_manifest(&runtime, &game, &saves).unwrap();
        let write = |kind: Option<PatchKind>| {
            let manifest = PatchManifest { kind, ..expected_manifest(&runtime, &game, &saves).unwrap() };
            fs::write(folder.join(PATCH_MANIFEST), serde_json::to_string(&manifest).unwrap()).unwrap();
        };
        // The character enums alone: the update volume, without the campaign menu's DLC option.
        write(Some(PatchKind::Characters));
        let args = launch_arguments(&runtime, Some(&game), &saves).unwrap();
        assert_eq!(args, [format!("--update_data_root={}", folder.display())]);
        assert_eq!(state(&runtime, Some(&game), &saves, true).entries[0].status, DlcStatus::NotInstalled);
        // No package needs a patch: nothing to start, with or without a patch file left.
        write(Some(PatchKind::None));
        assert!(launch_arguments(&runtime, Some(&game), &saves).unwrap().is_empty());
        fs::remove_file(folder.join(PATCH_FILE)).unwrap();
        assert_eq!(ready_patch(&runtime, &expected), Some(PatchKind::None));
        // A manifest from before the kinds is made again, which this runtime cannot do.
        write(None);
        assert!(launch_arguments(&runtime, Some(&game), &saves).unwrap().is_empty());
        // Nothing installed: no patch is asked for.
        fs::remove_dir_all(content_dir(&saves)).unwrap();
        assert!(launch_arguments(&runtime, Some(&game), &saves).unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lists_each_installed_pack_with_its_achievement_database_and_own_ids() {
        let saves = temp("pack-achievements");
        assert!(installed_pack_achievements(&saves).is_empty());
        // RAAM's Shadow, found by its first level, and two map packs, found by their content ID.
        let raams = content_dir(&saves).join("RAAMS");
        fs::create_dir_all(raams.join("GearGame/CookedXbox360")).unwrap();
        fs::write(raams.join(RAAMS_SHADOW_MARKER), b"").unwrap();
        let horde = content_dir(&saves).join(format!("{}4D", MAP_PACKS[0].1.to_uppercase()));
        let fenix = content_dir(&saves).join(format!("{}4D", MAP_PACKS[1].1.to_uppercase()));
        for folder in [&raams, &horde, &fenix] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("spa.bin"), b"XDBF").unwrap();
        }
        // An installed pack without a database is left out.
        let versus = content_dir(&saves).join(format!("{}4D", MAP_PACKS[3].1.to_uppercase()));
        fs::create_dir_all(&versus).unwrap();
        let listed = installed_pack_achievements(&saves);
        let keys: Vec<&str> = listed.iter().map(|(key, _, _)| *key).collect();
        assert_eq!(keys, ["hordeCommandPack", "raamsShadow", "fenixRising"]);
        assert_eq!(listed[0], ("hordeCommandPack", horde.join("spa.bin"), 51..=55));
        assert_eq!(listed[1], ("raamsShadow", raams.join("spa.bin"), 56..=65));
        assert_eq!(listed[2], ("fenixRising", fenix.join("spa.bin"), 66..=72));
        // Each pack's IDs follow the previous pack's, after the game's own 1 to 50.
        let mut next = 51;
        for (_, ids) in PACK_ACHIEVEMENTS {
            assert_eq!(*ids.start(), next);
            next = ids.end() + 1;
        }
        let _ = fs::remove_dir_all(&saves);
    }

    /// A package's header as the console writes it: magic, content ID, content type and title ID.
    fn header(magic: &[u8; 4], content_id: &str, content_type: u32, title_id: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; HEADER_LEN];
        bytes[..4].copy_from_slice(magic);
        for (i, pair) in content_id.as_bytes().chunks(2).enumerate() {
            bytes[CONTENT_ID_OFFSET + i] = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
        }
        bytes[CONTENT_TYPE_OFFSET..CONTENT_TYPE_OFFSET + 4].copy_from_slice(&content_type.to_be_bytes());
        bytes[TITLE_ID_OFFSET..TITLE_ID_OFFSET + 4].copy_from_slice(&title_id.to_be_bytes());
        bytes
    }

    #[test]
    fn recognises_each_map_pack_by_its_content_id() {
        let root = temp("identify");
        for (key, content_id) in MAP_PACKS {
            let package = root.join(key);
            fs::write(&package, header(b"LIVE", content_id, MARKETPLACE_CONTENT, GEARS_OF_WAR_3)).unwrap();
            assert_eq!(identify(&package), Ok(Package::MapPack(key)));
        }
        // Other downloadable content of the game (RAAM's Shadow, skins) installs but is no map pack.
        let other = root.join("other");
        fs::write(&other, header(b"PIRS", &"11".repeat(20), MARKETPLACE_CONTENT, GEARS_OF_WAR_3)).unwrap();
        assert_eq!(identify(&other), Ok(Package::Other));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_a_wrong_or_damaged_package() {
        let root = temp("refuse");
        let (_, pack) = MAP_PACKS[0];
        let check = |name: &str, bytes: Vec<u8>| {
            let path = root.join(name);
            fs::write(&path, bytes).unwrap();
            identify(&path).unwrap_err()
        };
        assert!(check("text", b"just some text".to_vec()).contains("not an Xbox 360 content package"));
        assert!(check("empty", Vec::new()).contains("not an Xbox 360 content package"));
        assert!(check("cut", header(b"LIVE", pack, MARKETPLACE_CONTENT, GEARS_OF_WAR_3)[..100].to_vec())
            .contains("damaged"));
        assert!(check("game", header(b"LIVE", pack, MARKETPLACE_CONTENT, 0x4D5307E6)).contains("Gears of War 3"));
        assert!(check("kind", header(b"LIVE", pack, 0x1, GEARS_OF_WAR_3)).contains("downloadable content"));
        assert!(identify(&root.join("missing")).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lists_and_removes_only_the_folder_of_a_map_pack() {
        let saves = temp("remove");
        let content = content_dir(&saves);
        // One pack recorded at install time under any name, another found by its content ID.
        let recorded = content.join("renamed-by-the-player");
        let by_name = content.join(format!("{}4D", MAP_PACKS[1].1.to_uppercase()));
        let unrelated = content.join("SOMETHING-ELSE");
        for folder in [&recorded, &by_name, &unrelated] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("file"), b"data").unwrap();
        }
        record_pack(&saves, MAP_PACKS[0].0, "renamed-by-the-player").unwrap();
        let listed = state(&saves, None, &saves, true);
        let status = |id: &str| listed.entries.iter().find(|entry| entry.id == id).unwrap().status;
        assert_eq!(status("hordeCommandPack"), DlcStatus::Installed);
        assert_eq!(status("fenixRising"), DlcStatus::Installed);
        assert_eq!(status("forcesOfNature"), DlcStatus::NotInstalled);
        assert_eq!(listed.other_packages, 1);
        remove(&saves, "hordeCommandPack").unwrap();
        assert!(!recorded.exists() && by_name.exists() && unrelated.exists());
        assert!(load_registry(&saves).is_empty());
        remove(&saves, "fenixRising").unwrap();
        assert!(!by_name.exists() && unrelated.exists());
        assert!(remove(&saves, "fenixRising").is_err());
        assert!(remove(&saves, "not-a-pack").is_err());
        let _ = fs::remove_dir_all(&saves);
    }

    #[test]
    fn a_recorded_folder_name_cannot_leave_the_content_folder() {
        let saves = temp("escape");
        let outside = saves.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(content_dir(&saves)).unwrap();
        record_pack(&saves, MAP_PACKS[0].0, "../../../../outside").unwrap();
        assert!(pack_folder(&saves, MAP_PACKS[0].0).is_none());
        assert!(remove(&saves, MAP_PACKS[0].0).is_err());
        assert!(outside.exists());
        let _ = fs::remove_dir_all(&saves);
    }
}
