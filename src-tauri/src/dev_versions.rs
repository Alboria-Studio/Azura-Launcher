//! Azura (DEV) only: installs the latest test or release version of Azura as a development build.
//!
//! A published version's runtime comes from a player kit, which is built without the development
//! tools (debug scripts, development keys). To try that same version with them, the development
//! launcher builds it here from the Azura commit its kit was built from:
//!
//! 1. the channel's manifest names its latest version (`launcher-updates/testing/latest.json` for
//!    test builds, `launcher-updates/latest.json` for releases);
//! 2. that version's kit record (`launcher-v<version>/kit.toml`) names the kit version and the
//!    Azura commit (`revision`); the commit carries the tag `kit-<kit version>` in Azura;
//! 3. a worktree of the Azura project kept for the channel
//!    (`<projects>/.worktrees/<project>/dev-<channel>`, detached, so no branch of the project is
//!    touched) is moved to that commit. Its SDK is an APFS clone of the project's `sdk/` (it gets
//!    the commit's own patches, so it cannot be shared), and its `runtime/game/default.xex` an
//!    APFS clone of the project's (the code generator refuses a game file outside the game folder,
//!    so it cannot be a link);
//! 4. `scripts/build.sh` builds it there (a development build, as it always is), with its output in
//!    the launcher's build folder (`build/dev-<channel>/build.log`), and the build is installed as a
//!    project build is (`install.rs`). A file beside the runtime (`dev-version.json`) records which
//!    version it is, so the interface can show it and a newer checkout build does not replace it.
//!
//! Each channel keeps its worktree, so the next version rebuilds only what changed. Nothing built
//! here leaves the computer.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

/// The release channel's manifest (`plugins.updater.endpoints` in `tauri.conf.json`).
const RELEASE_MANIFEST: &str = "https://updates.alboria.org/launcher-updates/latest.json";
/// The testing channel's manifest (`updater.rs`).
const TESTING_MANIFEST: &str = "https://updates.alboria.org/launcher-updates/testing/latest.json";
/// Where each published version's files are, its kit record among them.
const VERSIONS_BASE: &str = "https://updates.alboria.org";
/// The file beside the installed runtime that says which published version it was built from.
pub const MARKER_FILE: &str = "dev-version.json";
/// The file in a channel's worktree that says which commit its SDK was last prepared for. Inside
/// `sdk/`, which git ignores, so moving the worktree (`git clean`) keeps it.
const WORKTREE_STATE: &str = "sdk/launcher-dev-build.json";
/// The SDK source tree inside the project's `sdk/` folder (scripts/build.sh's SDK_SRC).
const SDK_SOURCE: &str = "sdk/rexglue-0.10.0-src";

/// A channel of published versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Test,
    Release,
}

impl Channel {
    pub fn parse(name: &str) -> Result<Channel, String> {
        match name {
            "test" => Ok(Channel::Test),
            "release" => Ok(Channel::Release),
            other => Err(format!("not a channel: {other}")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Channel::Test => "test",
            Channel::Release => "release",
        }
    }

    fn manifest(self) -> &'static str {
        match self {
            Channel::Test => TESTING_MANIFEST,
            Channel::Release => RELEASE_MANIFEST,
        }
    }
}

/// A published version and the Azura commit its kit was built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Published {
    pub channel: Channel,
    /// The launcher version, as the channel publishes it (`0.7.7-test.2`).
    pub version: String,
    /// The kit's version (`0.7.6-test.1` for a release that promoted that test build's kit).
    pub kit_version: String,
    /// The Azura commit, in full once it has been resolved from the kit's tag.
    pub revision: String,
}

/// The version a channel's manifest names.
fn manifest_version(text: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Manifest {
        version: String,
    }
    let manifest: Manifest = serde_json::from_str(text).map_err(|e| format!("the channel's manifest: {e}"))?;
    let version = manifest.version.trim_start_matches('v').to_string();
    if version.is_empty() || !version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(format!("the channel's manifest names an odd version: {version}"));
    }
    Ok(version)
}

/// The kit version and Azura commit a kit record (`kit.toml`) names.
fn kit_record(text: &str) -> Result<(String, String), String> {
    #[derive(Deserialize)]
    struct Record {
        version: Option<String>,
        revision: String,
    }
    let record: Record = toml::from_str(text).map_err(|e| format!("the kit record: {e}"))?;
    let revision = record.revision.trim().to_string();
    if revision.len() < 7 || !revision.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("the kit record names no commit: {revision}"));
    }
    // Kits from before kit versions existed have none; their tag cannot be found either.
    let kit_version = record.version.ok_or("the kit record has no kit version, so no kit tag to fetch")?;
    Ok((kit_version, revision))
}

/// Asks the channel's manifest and kit record which version is the latest and which commit it is.
pub async fn latest(channel: Channel) -> Result<Published, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let get = |url: String| {
        let http = http.clone();
        async move {
            let response = http.get(&url).send().await.map_err(|e| format!("{url}: {e}"))?;
            if !response.status().is_success() {
                return Err(format!("{url}: {}", response.status()));
            }
            response.text().await.map_err(|e| format!("{url}: {e}"))
        }
    };
    let version = manifest_version(&get(channel.manifest().to_string()).await?)?;
    let (kit_version, revision) = kit_record(&get(format!("{VERSIONS_BASE}/launcher-v{version}/kit.toml")).await?)?;
    Ok(Published { channel, version, kit_version, revision })
}

/// The worktree of `project` kept for `channel`: `<projects>/.worktrees/<project>/dev-<channel>`,
/// where every worktree of the project lives.
pub fn worktree_dir(project: &Path, channel: Channel) -> Result<PathBuf, String> {
    let name = project.file_name().ok_or_else(|| format!("{}: not a project folder", project.display()))?;
    let parent = project.parent().ok_or_else(|| format!("{}: not a project folder", project.display()))?;
    Ok(parent.join(".worktrees").join(name).join(format!("dev-{}", channel.name())))
}

/// Runs git with `args` in `dir`, returning its output; its error output becomes the error.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git").arg("-C").arg(dir).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !output.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// What a channel's worktree was last prepared for.
#[derive(Debug, Default, Serialize, Deserialize)]
struct WorktreeState {
    commit: String,
}

/// Resolves the version's commit through its kit tag (fetched from the project's origin) and
/// checks it is the commit the kit record names; returns it in full.
fn resolve_commit(project: &Path, published: &Published) -> Result<String, String> {
    let tag = format!("kit-{}", published.kit_version);
    git(project, &["fetch", "--quiet", "origin", &format!("refs/tags/{tag}:refs/tags/{tag}")])?;
    let commit = git(project, &["rev-parse", &format!("refs/tags/{tag}^{{commit}}")])?;
    if !commit.starts_with(&published.revision) {
        return Err(format!("the tag {tag} is at {commit}, but the kit record names {}", published.revision));
    }
    Ok(commit)
}

/// Copies `from` to `to` as an APFS clone (no space used until one of them changes), or as a plain
/// copy where the disk cannot clone.
fn clone_tree(from: &Path, to: &Path) -> Result<(), String> {
    let cloned = Command::new("cp").arg("-cR").arg(from).arg(to).status().map(|s| s.success()).unwrap_or(false);
    if cloned {
        return Ok(());
    }
    let _ = fs::remove_dir_all(to);
    let copied = Command::new("cp").arg("-R").arg(from).arg(to).status().map_err(|e| format!("cp: {e}"))?;
    copied.success().then_some(()).ok_or_else(|| format!("could not copy {} to {}", from.display(), to.display()))
}

/// Puts the SDK source back as git has it, without our patches, so scripts/build.sh applies the
/// commit's own. Its build folders (ignored files) stay, for an incremental build.
fn reset_sdk_source(worktree: &Path) -> Result<(), String> {
    let source = worktree.join(SDK_SOURCE);
    git(&source, &["reset", "--quiet", "--hard"])?;
    git(&source, &["clean", "--quiet", "-fd"])?;
    git(&source, &["submodule", "foreach", "--quiet", "--recursive", "git reset --quiet --hard && git clean --quiet -fd"])?;
    let stamp = worktree.join(format!("{SDK_SOURCE}.patches.sha256"));
    match fs::remove_file(&stamp) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {error}", stamp.display())),
        _ => Ok(()),
    }
}

/// Makes the channel's worktree hold `commit`, ready for scripts/build.sh: created on first use,
/// moved to the commit otherwise (it belongs to the launcher, so its tracked files are put back as
/// the commit has them), with its own SDK and a clone of the project's game executable.
fn prepare_worktree(project: &Path, worktree: &Path, commit: &str) -> Result<(), String> {
    if worktree.join(".git").exists() {
        git(worktree, &["checkout", "--quiet", "--force", "--detach", commit])?;
        git(worktree, &["clean", "--quiet", "-fd"])?;
    } else {
        if let Some(parent) = worktree.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        git(project, &["worktree", "add", "--quiet", "--detach", &worktree.to_string_lossy(), commit])?;
    }
    let sdk = worktree.join("sdk");
    if !sdk.exists() {
        clone_tree(&project.join("sdk"), &sdk)?;
    }
    let state_file = worktree.join(WORKTREE_STATE);
    let state: WorktreeState = fs::read_to_string(&state_file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    if state.commit != commit {
        reset_sdk_source(worktree)?;
    }
    let game = worktree.join("runtime/game");
    fs::create_dir_all(&game).map_err(|e| format!("{}: {e}", game.display()))?;
    let xex = game.join("default.xex");
    // A link (left by an earlier launcher) is replaced: the code generator would refuse it.
    if fs::symlink_metadata(&xex).is_ok_and(|meta| meta.file_type().is_symlink()) {
        fs::remove_file(&xex).map_err(|e| format!("{}: {e}", xex.display()))?;
    }
    if fs::symlink_metadata(&xex).is_err() {
        let source = project.join("runtime/game/default.xex");
        if !source.is_file() {
            return Err(format!("{} not found: the build needs the game executable", source.display()));
        }
        clone_tree(&source, &xex)?;
    }
    let text = serde_json::to_string(&WorktreeState { commit: commit.to_string() }).map_err(|e| e.to_string())?;
    fs::write(&state_file, text).map_err(|e| format!("{}: {e}", state_file.display()))
}

/// Runs scripts/build.sh in `worktree`, its output going to `log` and each step (its `==> ` lines)
/// to `step`. Returns the build folder it made.
fn run_build(worktree: &Path, log: &Path, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut file = fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let mut child = Command::new("bash")
        .arg("-c")
        .arg("scripts/build.sh relwithdebinfo 2>&1")
        .current_dir(worktree)
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("scripts/build.sh: {e}"))?;
    if let Some(output) = child.stdout.take() {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let _ = writeln!(file, "{line}");
            if let Some(name) = line.strip_prefix("==> ") {
                step(name);
            }
        }
    }
    let status = child.wait().map_err(|e| format!("scripts/build.sh: {e}"))?;
    if !status.success() {
        return Err(format!("scripts/build.sh failed; its output is in {}", log.display()));
    }
    crate::install::project_build(worktree).ok_or_else(|| format!("scripts/build.sh made no runtime build in {}", worktree.display()))
}

/// Builds `published` in its channel's worktree of `project` and returns the build folder,
/// with the version's commit resolved in full. `log` is where the build's output goes.
pub fn build(project: &Path, published: &Published, log: &Path, step: &dyn Fn(&str)) -> Result<(PathBuf, Published), String> {
    step("Fetching the version's commit");
    let commit = resolve_commit(project, published)?;
    let worktree = worktree_dir(project, published.channel)?;
    step("Preparing the worktree");
    prepare_worktree(project, &worktree, &commit)?;
    let build = run_build(&worktree, log, step)?;
    Ok((build, Published { revision: commit, ..published.clone() }))
}

/// The published version the installed runtime was built from, if it was.
pub fn installed(runtime_dir: &Path) -> Option<Published> {
    fs::read_to_string(runtime_dir.join(MARKER_FILE)).ok().and_then(|text| serde_json::from_str(&text).ok())
}

/// Records beside the runtime that it is `published`'s development build.
pub fn mark_installed(runtime_dir: &Path, published: &Published) -> Result<(), String> {
    let text = serde_json::to_string_pretty(published).map_err(|e| e.to_string())?;
    fs::write(runtime_dir.join(MARKER_FILE), text).map_err(|e| e.to_string())
}

/// Forgets which published version the runtime is (it is about to be the checkout's build).
pub fn clear_installed(runtime_dir: &Path) -> Result<(), String> {
    match fs::remove_file(runtime_dir.join(MARKER_FILE)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempFolder;

    #[test]
    fn reads_the_version_a_manifest_names() {
        assert_eq!(manifest_version(r#"{"version":"0.7.7-test.2","platforms":{}}"#).unwrap(), "0.7.7-test.2");
        assert_eq!(manifest_version(r#"{"version":"v0.7.6"}"#).unwrap(), "0.7.6");
        assert!(manifest_version(r#"{"version":"../etc"}"#).is_err());
        assert!(manifest_version("not json").is_err());
    }

    #[test]
    fn reads_the_kit_version_and_commit_of_a_kit_record() {
        let record = "# header\nversion = \"0.7.6-test.1\"\nrevision = \"c5e199d\"\n\n[sha256]\nmac-arm64 = \"00\"\n";
        assert_eq!(kit_record(record).unwrap(), ("0.7.6-test.1".to_string(), "c5e199d".to_string()));
        assert!(kit_record("revision = \"c5e199d\"\n").is_err(), "no kit version, so no tag");
        assert!(kit_record("version = \"0.7.6\"\nrevision = \"main\"\n").is_err(), "not a commit");
    }

    #[test]
    fn keeps_each_channel_in_the_projects_worktrees_folder() {
        let project = Path::new("/Users/someone/Developing/Gears3-Azura");
        assert_eq!(
            worktree_dir(project, Channel::Test).unwrap(),
            Path::new("/Users/someone/Developing/.worktrees/Gears3-Azura/dev-test")
        );
        assert_eq!(
            worktree_dir(project, Channel::Release).unwrap(),
            Path::new("/Users/someone/Developing/.worktrees/Gears3-Azura/dev-release")
        );
        assert!(Channel::parse("stable").is_err());
    }

    #[test]
    fn records_and_forgets_the_installed_version() {
        let runtime = TempFolder::new("dev-version");
        assert_eq!(installed(&runtime), None);
        let published = Published {
            channel: Channel::Test,
            version: "0.7.7-test.2".into(),
            kit_version: "0.7.7-test.2".into(),
            revision: "2f4fe86750cd6f1e997b197d9ed6683c9c23b35c".into(),
        };
        mark_installed(&runtime, &published).unwrap();
        assert_eq!(installed(&runtime), Some(published));
        clear_installed(&runtime).unwrap();
        assert_eq!(installed(&runtime), None);
        clear_installed(&runtime).unwrap();
    }

    /// A project with one commit tagged as a kit, a game executable and an SDK source tree that
    /// is a git checkout, as scripts/build.sh expects them.
    #[cfg(unix)]
    fn fake_project(root: &Path) -> (PathBuf, String) {
        let project = root.join("Gears3-Azura");
        fs::create_dir_all(project.join("runtime/game")).unwrap();
        fs::write(project.join("runtime/game/default.xex"), b"xex").unwrap();
        fs::write(project.join(".gitignore"), "sdk/\nruntime/game/\n").unwrap();
        fs::write(project.join("README.md"), "one").unwrap();
        let sdk = project.join(SDK_SOURCE);
        fs::create_dir_all(&sdk).unwrap();
        fs::write(sdk.join("source.cpp"), "clean").unwrap();
        for (dir, files) in [(&sdk, "."), (&project, ".")] {
            git(dir, &["init", "--quiet"]).unwrap();
            git(dir, &["-c", "user.name=t", "-c", "user.email=t@t", "add", files]).unwrap();
            git(dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-m", "one"]).unwrap();
        }
        let commit = git(&project, &["rev-parse", "HEAD"]).unwrap();
        (project, commit)
    }

    /// The whole path on this computer's Azura project: asks the testing channel, builds its
    /// latest version in the project's dev-test worktree and prints how long it took. Run by hand
    /// (`cargo test --features dev -- --ignored --nocapture builds_the_latest_test_version`): the
    /// first build of a channel takes a long while.
    #[test]
    #[ignore]
    fn builds_the_latest_test_version() {
        let runtime = tauri::async_runtime::block_on(latest(Channel::Test)).unwrap();
        let project = crate::install::built_in_project();
        let log = std::env::temp_dir().join("azura-dev-test-build.log");
        let started = std::time::Instant::now();
        let step = |text: &str| println!("{:>6} s  {text}", started.elapsed().as_secs());
        let (build, built) = build(&project, &runtime, &log, &step).unwrap();
        println!("{} ({}) built in {} s: {}", built.version, built.revision, started.elapsed().as_secs(), build.display());
    }

    #[cfg(unix)]
    #[test]
    fn prepares_a_worktree_with_its_own_sdk_and_the_projects_game() {
        let root = TempFolder::new("dev-worktree");
        let (project, commit) = fake_project(&root);
        let worktree = worktree_dir(&project, Channel::Test).unwrap();
        prepare_worktree(&project, &worktree, &commit).unwrap();
        assert_eq!(git(&worktree, &["rev-parse", "HEAD"]).unwrap(), commit);
        assert!(git(&worktree, &["symbolic-ref", "-q", "HEAD"]).is_err(), "detached, on no branch");
        let xex = worktree.join("runtime/game/default.xex");
        assert!(fs::symlink_metadata(&xex).unwrap().file_type().is_file(), "a real file, not a link");
        assert_eq!(fs::read(&xex).unwrap(), b"xex");
        // The SDK is the worktree's own: patching it leaves the project's alone.
        let source = worktree.join(SDK_SOURCE).join("source.cpp");
        fs::write(&source, "patched").unwrap();
        assert_eq!(fs::read_to_string(project.join(SDK_SOURCE).join("source.cpp")).unwrap(), "clean");
        // Same commit again: the patched SDK stays, for an incremental build, even after an
        // untracked file in the worktree is cleaned away.
        fs::write(worktree.join("stray.txt"), "untracked").unwrap();
        prepare_worktree(&project, &worktree, &commit).unwrap();
        assert_eq!(fs::read_to_string(&source).unwrap(), "patched");
        // Another commit: the SDK goes back to clean, for that commit's patches.
        fs::write(project.join("README.md"), "two").unwrap();
        git(&project, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-am", "two"]).unwrap();
        let second = git(&project, &["rev-parse", "HEAD"]).unwrap();
        prepare_worktree(&project, &worktree, &second).unwrap();
        assert_eq!(git(&worktree, &["rev-parse", "HEAD"]).unwrap(), second);
        assert_eq!(fs::read_to_string(&source).unwrap(), "clean");
        // The project's own branch never moved.
        assert_eq!(git(&project, &["rev-parse", "HEAD"]).unwrap(), second);
    }
}
