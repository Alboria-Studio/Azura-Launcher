//! The level images' upscale: an installation step that enlarges the game's chapter and map
//! pictures four times, on this computer, for the runtime's loading screen.
//!
//! The pictures are the player's own: `azura --export_level_images=<folder>` reads them from their
//! copy of the game and their downloadable content, without a window or a GPU, and writes each as a
//! PNG with the hash of its bytes as the game stores them (`runtime/src/level_image_export.h`). The
//! launcher then runs Real-ESRGAN x4plus on each one, with the engine of the platform:
//!
//! - macOS: `azura-upscale`, the launcher's own helper, which runs the model converted to Core ML
//!   (on the GPU and the Neural Engine through Metal, without Vulkan or MoltenVK);
//! - Linux and Windows: `realesrgan-ncnn-vulkan`, the author's own program, on Vulkan.
//!
//! The results go into `<saves folder>/generated-textures/`, the folder the runtime reads, with
//! `manifest.json` listing each picture by its object path:
//!
//! ```json
//! {"format":1,"textures":{"UI_Portraits_G3.MP.T_Portraits_MP_Hanover":{
//!   "source_hash":"ee4eb6f5e0a41826","file":"levels/ee4eb6f5e0a41826.png",
//!   "width":1632,"height":960,"model":"realesrgan-x4plus","scale":4}}}
//! ```
//!
//! The runtime uses an entry only while its `source_hash` is the hash of the picture the game has
//! now, so a changed picture falls back to the runtime's softened rescale until the step makes it
//! again (`runtime/src/loading/generated_textures.h`). The manifest is written after every picture,
//! so a step that is cancelled or quit keeps what it made, and the next one starts where it left off:
//! a picture whose entry already matches is skipped. A new downloadable pack brings new pictures,
//! which are the only ones the next step makes. Nothing made here leaves this computer.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The folder of the saves folder the runtime reads the generated textures from.
pub const GENERATED_FOLDER: &str = "generated-textures";

/// The list of generated textures in that folder.
pub const MANIFEST_FILE: &str = "manifest.json";

/// The format of the manifest this launcher writes and the runtime reads.
pub const MANIFEST_FORMAT: u32 = 1;

/// The subfolder of the level pictures, each named after its source hash.
const LEVELS_FOLDER: &str = "levels";

/// The model's name in the manifest, and its scale.
pub const MODEL: &str = "realesrgan-x4plus";
pub const SCALE: u32 = 4;

/// The file the runtime's export writes last, so its presence means the export is complete.
const EXPORT_FILE: &str = "levels.json";

/// How long the runtime may take to export the pictures before it is stopped. It takes a few
/// seconds on an idle Mac (the disc's front-end package is the largest read), but much longer on a
/// computer busy with other work, so the margin is wide: a stopped export fails the whole step.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(300);

/// How long one picture may take before its engine is stopped. A 408 px picture takes a few
/// seconds; a stuck engine (a driver that hangs) must not block the step for good.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(180);

/// One picture of the runtime's export.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ExportedImage {
    pub path: String,
    pub source_hash: String,
    pub file: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize)]
struct Export {
    format: u32,
    images: Vec<ExportedImage>,
}

/// One generated texture, as the manifest lists it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ManifestEntry {
    pub source_hash: String,
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub model: String,
    pub scale: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub format: u32,
    pub textures: BTreeMap<String, ManifestEntry>,
}

impl Default for Manifest {
    fn default() -> Self {
        Manifest { format: MANIFEST_FORMAT, textures: BTreeMap::new() }
    }
}

/// What the step reports as it goes, for the launcher's bar.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Pictures ready, the ones already made by an earlier step included.
    pub done: usize,
    /// Every picture the game has.
    pub total: usize,
}

/// How a step ended.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub done: usize,
    pub total: usize,
    /// Pictures made by this step (the rest were already there).
    pub made: usize,
    /// Pictures the engine could not make: the runtime softens those instead.
    pub failed: usize,
    pub cancelled: bool,
    pub seconds: f64,
}

/// The program that upscales one picture, with its arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Engine {
    pub program: PathBuf,
    kind: EngineKind,
    /// The model: the compiled Core ML model (macOS) or the folder of the ncnn files.
    pub model: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EngineKind {
    CoreMl,
    Ncnn,
}

/// The folder of the upscaler among the launcher's resources.
pub const UPSCALER_FOLDER: &str = "upscaler";

impl Engine {
    /// The engine this platform ships, in the launcher's resources (`resources/upscaler/`).
    pub fn for_platform(resources: &Path) -> Engine {
        let folder = resources.join(UPSCALER_FOLDER);
        if cfg!(target_os = "macos") {
            Engine {
                program: folder.join("azura-upscale"),
                kind: EngineKind::CoreMl,
                model: folder.join("RealESRGAN_x4plus.mlmodelc"),
            }
        } else {
            let program = if cfg!(windows) { "realesrgan-ncnn-vulkan.exe" } else { "realesrgan-ncnn-vulkan" };
            Engine { program: folder.join(program), kind: EngineKind::Ncnn, model: folder.join("models") }
        }
    }

    /// Whether the engine's program and model are there.
    pub fn is_present(&self) -> bool {
        self.program.is_file() && self.model.exists()
    }

    /// The arguments that upscale `input` (PNG) into `output` (PNG).
    pub fn arguments(&self, input: &Path, output: &Path) -> Vec<String> {
        let (input, output, model) = (input.display().to_string(), output.display().to_string(), self.model.display().to_string());
        match self.kind {
            EngineKind::CoreMl => vec!["--model".into(), model, "--input".into(), input, "--output".into(), output],
            // -n names the model's files in -m; -s its scale; -f the output format.
            EngineKind::Ncnn => vec![
                "-i".into(),
                input,
                "-o".into(),
                output,
                "-n".into(),
                MODEL.into(),
                "-s".into(),
                SCALE.to_string(),
                "-m".into(),
                model,
                "-f".into(),
                "png".into(),
            ],
        }
    }
}

/// The manifest in `folder`, or an empty one when there is none or it cannot be read (the step
/// then makes every picture again).
pub fn read_manifest(folder: &Path) -> Manifest {
    fs::read(folder.join(MANIFEST_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Manifest>(&bytes).ok())
        .filter(|manifest| manifest.format == MANIFEST_FORMAT)
        .unwrap_or_default()
}

/// Writes `manifest` to `folder` through a temporary file, so the runtime never reads half of one.
pub fn write_manifest(folder: &Path, manifest: &Manifest) -> Result<(), String> {
    let text = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    write_atomically(&folder.join(MANIFEST_FILE), text.as_bytes())
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes).map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    fs::rename(&partial, path).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Whether `entry` is a finished picture for `image`: the same source, made by this model, and its
/// file still in `folder`.
fn is_done(entry: Option<&ManifestEntry>, image: &ExportedImage, folder: &Path) -> bool {
    entry.is_some_and(|entry| {
        entry.source_hash == image.source_hash && entry.model == MODEL && entry.scale == SCALE && folder.join(&entry.file).is_file()
    })
}

/// The pictures of `images` the step still has to make, given the manifest it has.
pub fn pending<'a>(images: &'a [ExportedImage], manifest: &Manifest, folder: &Path) -> Vec<&'a ExportedImage> {
    images.iter().filter(|image| !is_done(manifest.textures.get(&image.path), image, folder)).collect()
}

/// Drops the entries of pictures the game no longer has (a pack removed) and deletes their files.
pub fn prune(manifest: &mut Manifest, images: &[ExportedImage], folder: &Path) {
    let present: BTreeSet<&str> = images.iter().map(|image| image.path.as_str()).collect();
    let gone: Vec<String> = manifest.textures.keys().filter(|path| !present.contains(path.as_str())).cloned().collect();
    for path in gone {
        if let Some(entry) = manifest.textures.remove(&path) {
            let _ = fs::remove_file(folder.join(entry.file));
        }
    }
}

/// The relative file of a picture's upscaled copy: by source hash, which is all a file name needs
/// (the export checked it is 16 hex digits).
pub fn output_file(image: &ExportedImage) -> String {
    format!("{LEVELS_FOLDER}/{}.png", image.source_hash)
}

/// The width and height a PNG file declares (its IHDR chunk), or None.
pub fn png_size(path: &Path) -> Option<(u32, u32)> {
    let mut header = [0u8; 24];
    fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    if &header[..8] != b"\x89PNG\r\n\x1a\n" || &header[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(header[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(header[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

/// Whether a source hash is what the runtime writes: 16 lower-case hexadecimal digits.
fn valid_hash(hash: &str) -> bool {
    hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Reads the runtime's export from `folder`: its pictures, with any whose hash or file is not one
/// the export writes left out.
pub fn read_export(folder: &Path) -> Result<Vec<ExportedImage>, String> {
    let bytes = fs::read(folder.join(EXPORT_FILE)).map_err(|e| format!("the runtime wrote no {EXPORT_FILE}: {e}"))?;
    let export: Export = serde_json::from_slice(&bytes).map_err(|e| format!("{EXPORT_FILE} cannot be read: {e}"))?;
    if export.format != 1 {
        return Err(format!("{EXPORT_FILE} has format {}, not 1", export.format));
    }
    Ok(export
        .images
        .into_iter()
        .filter(|image| {
            valid_hash(&image.source_hash)
                && image.file.starts_with("images/")
                && !image.file.contains("..")
                && folder.join(&image.file).is_file()
        })
        .collect())
}

/// Runs `command` to its end, or stops it once `timeout` has passed or `cancel` is set. Ok(true)
/// when it exited successfully, Ok(false) when it failed, Err when it was stopped.
fn run_to_end(mut command: Command, timeout: Duration, cancel: &AtomicBool) -> Result<bool, String> {
    let mut child: Child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start {:?}: {e}", command.get_program()))?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(status.success());
        }
        if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancel.load(Ordering::SeqCst) { "cancelled".into() } else { "timed out".into() });
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Where the step works: the runtime that exports, the game it reads, the saves folder it writes
/// into, and a scratch folder of the launcher's for the export.
pub struct StepFolders<'a> {
    pub runtime_dir: &'a Path,
    pub game: &'a Path,
    pub saves: &'a Path,
    pub scratch: &'a Path,
}

/// Exports the game's pictures with the runtime (see the module's documentation) into
/// `scratch/export`, replacing an earlier export.
pub fn export(folders: &StepFolders, cancel: &AtomicBool) -> Result<Vec<ExportedImage>, String> {
    let out = folders.scratch.join("export");
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).map_err(|e| format!("cannot make {}: {e}", out.display()))?;
    let executable = crate::runtime::executable_path(folders.runtime_dir);
    let mut command = Command::new(&executable);
    crate::host_env::use_host_env(&mut command)
        .arg(format!("--game_data_root={}", folders.game.display()))
        .arg(format!("--user_data_root={}", folders.saves.display()))
        .arg(format!("--export_level_images={}", out.display()))
        .current_dir(folders.runtime_dir)
        // As for the achievements' export: no Dock icon for the second the export takes on macOS.
        .env(crate::achievements::MAC_BACKGROUND_APP_HINT, "1");
    match run_to_end(command, EXPORT_TIMEOUT, cancel)? {
        true => read_export(&out),
        false => Err("the runtime could not export the level pictures".into()),
    }
}

/// The whole step: exports the pictures, then makes each one still missing with `engine`,
/// writing the manifest after each. `progress` hears every picture done; `cancel` stops the step
/// between pictures (and the picture in progress), keeping what was made.
pub fn run_step(
    folders: &StepFolders,
    engine: &Engine,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<Outcome, String> {
    let started = Instant::now();
    if !engine.is_present() {
        return Err(format!("the upscaler is missing ({})", engine.program.display()));
    }
    let images = export(folders, cancel)?;
    let export_dir = folders.scratch.join("export");
    let folder = folders.saves.join(GENERATED_FOLDER);
    fs::create_dir_all(folder.join(LEVELS_FOLDER)).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;

    let mut manifest = read_manifest(&folder);
    prune(&mut manifest, &images, &folder);
    write_manifest(&folder, &manifest)?;
    let todo: Vec<ExportedImage> = pending(&images, &manifest, &folder).into_iter().cloned().collect();
    let total = images.len();
    let mut done = total - todo.len();
    let (mut made, mut failed, mut cancelled) = (0, 0, false);
    progress(Progress { done, total });

    let mut made_now: HashMap<String, (u32, u32)> = HashMap::new();
    for image in &todo {
        if cancel.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        let file = output_file(image);
        let target = folder.join(&file);
        // Several object paths can hold the same picture (one source hash): it is made once and
        // every path lists that file.
        if let Some(&(width, height)) = made_now.get(&file) {
            manifest.textures.insert(
                image.path.clone(),
                ManifestEntry { source_hash: image.source_hash.clone(), file, width, height, model: MODEL.into(), scale: SCALE },
            );
            write_manifest(&folder, &manifest)?;
            done += 1;
            progress(Progress { done, total });
            continue;
        }
        // The engine writes beside the final name, so a picture cut off half-way is never listed.
        let partial = folder.join(format!("{file}.partial.png"));
        let mut command = Command::new(&engine.program);
        command.args(engine.arguments(&export_dir.join(&image.file), &partial));
        if let Some(dir) = engine.program.parent() {
            command.current_dir(dir);
        }
        match run_to_end(command, PICTURE_TIMEOUT, cancel) {
            Err(reason) if reason == "cancelled" => {
                let _ = fs::remove_file(&partial);
                cancelled = true;
                break;
            }
            Ok(true) => match png_size(&partial) {
                Some((width, height)) if width == image.width * SCALE && height == image.height * SCALE => {
                    fs::rename(&partial, &target).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
                    made_now.insert(file.clone(), (width, height));
                    manifest.textures.insert(
                        image.path.clone(),
                        ManifestEntry {
                            source_hash: image.source_hash.clone(),
                            file,
                            width,
                            height,
                            model: MODEL.into(),
                            scale: SCALE,
                        },
                    );
                    write_manifest(&folder, &manifest)?;
                    made += 1;
                    done += 1;
                }
                size => {
                    log::warn!("level images: {} came out as {size:?}, not x{SCALE}", image.path);
                    let _ = fs::remove_file(&partial);
                    failed += 1;
                }
            },
            result => {
                log::warn!("level images: {} could not be upscaled ({result:?})", image.path);
                let _ = fs::remove_file(&partial);
                failed += 1;
            }
        }
        progress(Progress { done, total });
    }
    let _ = fs::remove_dir_all(&export_dir);
    Ok(Outcome { done, total, made, failed, cancelled, seconds: started.elapsed().as_secs_f64() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(path: &str, hash: &str) -> ExportedImage {
        ExportedImage { path: path.into(), source_hash: hash.into(), file: "images/0.png".into(), width: 408, height: 240 }
    }

    fn entry(hash: &str, file: &str) -> ManifestEntry {
        ManifestEntry { source_hash: hash.into(), file: file.into(), width: 1632, height: 960, model: MODEL.into(), scale: SCALE }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes
    }

    #[test]
    fn manifest_round_trips_in_the_runtime_format() {
        let dir = crate::test_support::TempFolder::new("level-images-manifest");
        let mut manifest = Manifest::default();
        manifest.textures.insert("UI_Portraits_G3.MP.T_Portraits_MP_Hanover".into(), entry("ee4eb6f5e0a41826", "levels/ee4eb6f5e0a41826.png"));
        write_manifest(&dir, &manifest).unwrap();
        let text = fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["format"], 1);
        let hanover = &json["textures"]["UI_Portraits_G3.MP.T_Portraits_MP_Hanover"];
        assert_eq!(hanover["source_hash"], "ee4eb6f5e0a41826");
        assert_eq!(hanover["file"], "levels/ee4eb6f5e0a41826.png");
        assert_eq!(hanover["width"], 1632);
        assert_eq!(hanover["model"], MODEL);
        assert_eq!(hanover["scale"], 4);
        assert_eq!(read_manifest(&dir), manifest);
        assert!(!dir.join("manifest.partial").exists());
    }

    #[test]
    fn a_missing_or_unreadable_manifest_reads_as_empty() {
        let dir = crate::test_support::TempFolder::new("level-images-empty");
        assert_eq!(read_manifest(&dir), Manifest::default());
        fs::write(dir.join(MANIFEST_FILE), "{not json").unwrap();
        assert_eq!(read_manifest(&dir), Manifest::default());
        fs::write(dir.join(MANIFEST_FILE), r#"{"format":2,"textures":{}}"#).unwrap();
        assert_eq!(read_manifest(&dir), Manifest::default());
    }

    #[test]
    fn only_new_changed_or_lost_pictures_are_pending() {
        let dir = crate::test_support::TempFolder::new("level-images-pending");
        fs::create_dir_all(dir.join("levels")).unwrap();
        fs::write(dir.join("levels/aaaaaaaaaaaaaaaa.png"), png(1632, 960)).unwrap();
        fs::write(dir.join("levels/bbbbbbbbbbbbbbbb.png"), png(1632, 960)).unwrap();
        let images = vec![
            image("Done", "aaaaaaaaaaaaaaaa"),
            image("Changed", "cccccccccccccccc"),
            image("FileLost", "dddddddddddddddd"),
            image("New", "eeeeeeeeeeeeeeee"),
        ];
        let mut manifest = Manifest::default();
        manifest.textures.insert("Done".into(), entry("aaaaaaaaaaaaaaaa", "levels/aaaaaaaaaaaaaaaa.png"));
        manifest.textures.insert("Changed".into(), entry("bbbbbbbbbbbbbbbb", "levels/bbbbbbbbbbbbbbbb.png"));
        manifest.textures.insert("FileLost".into(), entry("dddddddddddddddd", "levels/dddddddddddddddd.png"));
        let pending: Vec<&str> = pending(&images, &manifest, &dir).iter().map(|image| image.path.as_str()).collect();
        assert_eq!(pending, ["Changed", "FileLost", "New"]);

        // Another model's copy is made again too.
        manifest.textures.get_mut("Done").unwrap().model = "realesr-general-x4v3".into();
        assert_eq!(super::pending(&images, &manifest, &dir).len(), 4);
    }

    #[test]
    fn pictures_the_game_no_longer_has_are_dropped_with_their_files() {
        let dir = crate::test_support::TempFolder::new("level-images-prune");
        fs::create_dir_all(dir.join("levels")).unwrap();
        fs::write(dir.join("levels/ffffffffffffffff.png"), png(4, 4)).unwrap();
        let mut manifest = Manifest::default();
        manifest.textures.insert("RemovedPack".into(), entry("ffffffffffffffff", "levels/ffffffffffffffff.png"));
        manifest.textures.insert("Kept".into(), entry("aaaaaaaaaaaaaaaa", "levels/aaaaaaaaaaaaaaaa.png"));
        prune(&mut manifest, &[image("Kept", "aaaaaaaaaaaaaaaa")], &dir);
        assert_eq!(manifest.textures.keys().collect::<Vec<_>>(), ["Kept"]);
        assert!(!dir.join("levels/ffffffffffffffff.png").exists());
    }

    #[test]
    fn the_export_keeps_only_pictures_it_can_trust() {
        let dir = crate::test_support::TempFolder::new("level-images-export");
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::write(dir.join("images/0.png"), png(408, 240)).unwrap();
        fs::write(
            dir.join(EXPORT_FILE),
            r#"{"format":1,"images":[
              {"path":"Good","source_hash":"ee4eb6f5e0a41826","file":"images/0.png","width":408,"height":240},
              {"path":"BadHash","source_hash":"EE4EB6F5","file":"images/0.png","width":408,"height":240},
              {"path":"Outside","source_hash":"ee4eb6f5e0a41826","file":"images/../../x.png","width":408,"height":240},
              {"path":"NoFile","source_hash":"ee4eb6f5e0a41826","file":"images/9.png","width":408,"height":240}],
              "skipped":[]}"#,
        )
        .unwrap();
        let images = read_export(&dir).unwrap();
        assert_eq!(images.iter().map(|image| image.path.as_str()).collect::<Vec<_>>(), ["Good"]);
        fs::write(dir.join(EXPORT_FILE), r#"{"format":2,"images":[]}"#).unwrap();
        assert!(read_export(&dir).is_err());
    }

    #[test]
    fn png_sizes_are_read_from_the_header() {
        let dir = crate::test_support::TempFolder::new("level-images-png");
        fs::write(dir.join("a.png"), png(1632, 960)).unwrap();
        assert_eq!(png_size(&dir.join("a.png")), Some((1632, 960)));
        fs::write(dir.join("b.png"), b"not a png at all, long enough").unwrap();
        assert_eq!(png_size(&dir.join("b.png")), None);
        assert_eq!(png_size(&dir.join("missing.png")), None);
    }

    #[test]
    fn engines_get_the_arguments_their_programs_take() {
        let core_ml = Engine { program: "/r/upscaler/azura-upscale".into(), kind: EngineKind::CoreMl, model: "/r/upscaler/m.mlmodelc".into() };
        assert_eq!(
            core_ml.arguments(Path::new("/in.png"), Path::new("/out.png")),
            ["--model", "/r/upscaler/m.mlmodelc", "--input", "/in.png", "--output", "/out.png"]
        );
        let ncnn = Engine { program: "/r/upscaler/realesrgan-ncnn-vulkan".into(), kind: EngineKind::Ncnn, model: "/r/upscaler/models".into() };
        assert_eq!(
            ncnn.arguments(Path::new("/in.png"), Path::new("/out.png")),
            ["-i", "/in.png", "-o", "/out.png", "-n", "realesrgan-x4plus", "-s", "4", "-m", "/r/upscaler/models", "-f", "png"]
        );
        assert_eq!(output_file(&image("X", "ee4eb6f5e0a41826")), "levels/ee4eb6f5e0a41826.png");
    }
}

/// The whole step against a real runtime, game and engine, run by hand:
///
/// ```sh
/// AZURA_STEP_RUNTIME=<folder with azura> AZURA_STEP_GAME=<game> AZURA_STEP_SAVES=<saves> \
/// AZURA_STEP_ENGINE=<azura-upscale or realesrgan-ncnn-vulkan> \
/// AZURA_STEP_MODELS=<RealESRGAN_x4plus.mlmodelc or ncnn's models folder> \
///   cargo test --lib real_step -- --ignored --nocapture
/// ```
///
/// The engine's kind follows the program's name (azura-upscale is Core ML).
#[cfg(test)]
mod real_step {
    use super::*;

    #[test]
    #[ignore]
    fn real_step() {
        let var = |name: &str| PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set")));
        let (runtime, game, saves) = (var("AZURA_STEP_RUNTIME"), var("AZURA_STEP_GAME"), var("AZURA_STEP_SAVES"));
        let scratch = crate::test_support::TempFolder::new("level-images-real");
        let program = var("AZURA_STEP_ENGINE");
        let kind = if program.ends_with("azura-upscale") { EngineKind::CoreMl } else { EngineKind::Ncnn };
        let engine = Engine { program, kind, model: var("AZURA_STEP_MODELS") };
        let folders = StepFolders { runtime_dir: &runtime, game: &game, saves: &saves, scratch: &scratch };
        let cancel = AtomicBool::new(false);
        let outcome = run_step(&folders, &engine, &cancel, |progress| println!("{} / {}", progress.done, progress.total)).unwrap();
        println!("{outcome:?}");
        assert_eq!(outcome.failed, 0);
    }
}
