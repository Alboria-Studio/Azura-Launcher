//! Step 1's download and install of the Alboria app (contract section 3): download the installer
//! the signal names, check it, unpack it, check the app's code signature, and move it into
//! Applications.
//!
//! Nothing downloaded runs before every check passes:
//! 1. the installer's size and SHA-256 match the signal, which is itself signed;
//! 2. the zip holds exactly one app, under the expected name;
//! 3. `codesign --verify --deep --strict` passes with a designated requirement that pins Apple's
//!    Developer ID anchor, the app's bundle id and the Team ID the signed signal names
//!    (`app.team_id`), and `spctl --assess --type execute` accepts it (notarized). The development
//!    launcher, whose app is built on this Mac and signed ad hoc, checks the signature and the
//!    bundle id only.
//!
//! The zip is unpacked with `ditto`, Apple's own tool, because an app bundle holds symbolic links
//! and permissions that a plain unzip can lose, and a bundle that loses them no longer passes its
//! signature check.

use std::ffi::CString;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::signal;
use super::Failure;

/// How long the download may stay silent before it fails (it resumes at the next start).
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// The app the hand-over installs: its bundle id and its name in Applications. The published
/// launcher hands over only to the published app, the development one only to the development app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppIdentity {
    pub bundle_id: &'static str,
    pub bundle_name: &'static str,
}

/// The published Alboria app.
#[cfg(not(feature = "dev"))]
pub const TARGET_APP: AppIdentity = AppIdentity { bundle_id: "org.alboria.app", bundle_name: "Alboria App.app" };
/// The development Alboria app, which only the development launcher hands over to.
#[cfg(feature = "dev")]
pub const TARGET_APP: AppIdentity = AppIdentity { bundle_id: "org.alboria.app.dev", bundle_name: "Alboria App (DEV).app" };

/// Which code signatures are accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignaturePolicy {
    /// Signed with Alboria's Developer ID (the signal's Team ID) and notarized: the only policy of
    /// the published launcher. `spctl` alone accepts any notarized developer, hence the Team ID.
    #[cfg_attr(feature = "dev", allow(dead_code))]
    Alboria { team_id: String },
    /// Any valid signature, ad hoc included, with the right bundle id: the development launcher,
    /// whose app is built on this Mac.
    #[cfg(any(feature = "dev", test))]
    AdHoc,
}

/// The designated requirement an app signed by Alboria meets: Apple's Developer ID anchor, the
/// bundle id and the Team ID.
fn requirement(bundle_id: &str, team_id: &str) -> String {
    format!(
        "anchor apple generic and identifier \"{bundle_id}\" and certificate leaf[subject.OU] = \"{team_id}\" \
         and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
    )
}

/// Runs a tool and says whether it succeeded; its error output is logged.
fn succeeds(command: &mut Command) -> bool {
    match command.output() {
        Ok(output) if output.status.success() => true,
        Ok(output) => {
            log::warn!("{command:?} refused: {}", String::from_utf8_lossy(&output.stderr).trim());
            false
        }
        Err(error) => {
            log::warn!("{command:?} could not run: {error}");
            false
        }
    }
}

/// Checks `app`'s code signature under `policy` (step 2 of the checks above).
pub fn check_signature(app: &Path, identity: AppIdentity, policy: &SignaturePolicy) -> Result<(), Failure> {
    let refused = |why: &str| Failure::new("signature_invalid", format!("{}: {why}", app.display()));
    if bundle_info(app).map(|(id, _)| id).as_deref() != Some(identity.bundle_id) {
        return Err(refused("not the expected app"));
    }
    match policy {
        SignaturePolicy::Alboria { team_id } => {
            if team_id.is_empty() || !team_id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                return Err(refused("the signal names no valid Team ID"));
            }
            let pinned = format!("={}", requirement(identity.bundle_id, team_id));
            if !succeeds(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", "--test-requirement"]).arg(&pinned).arg(app)) {
                return Err(refused("its code signature is not Alboria's"));
            }
            if !succeeds(Command::new("/usr/sbin/spctl").args(["--assess", "--type", "execute"]).arg(app)) {
                return Err(refused("Gatekeeper does not accept it"));
            }
        }
        #[cfg(any(feature = "dev", test))]
        SignaturePolicy::AdHoc => {
            if !succeeds(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(app)) {
                return Err(refused("its code signature is not valid"));
            }
        }
    }
    Ok(())
}

/// An app's bundle id and version (`CFBundleIdentifier`, `CFBundleShortVersionString`).
pub fn bundle_info(app: &Path) -> Option<(String, String)> {
    let plist = app.join("Contents/Info.plist");
    let read = |key: &str| -> Option<String> {
        let output = Command::new("/usr/bin/plutil").args(["-extract", key, "raw", "-o", "-"]).arg(&plist).output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()).filter(|value| !value.is_empty())
    };
    Some((read("CFBundleIdentifier")?, read("CFBundleShortVersionString")?))
}

/// This Mac's macOS version (`26.1`).
pub fn macos_version() -> Option<String> {
    let output = Command::new("/usr/bin/sw_vers").arg("-productVersion").output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Whether the dotted version `have` is at least `need`, comparing each number (`26.0` < `26.0.1`
/// < `27`). A version that is not dotted numbers is never enough.
pub fn version_at_least(have: &str, need: &str) -> bool {
    let numbers = |text: &str| text.trim().split('.').map(|part| part.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    let (Some(mut have), Some(mut need)) = (numbers(have), numbers(need)) else { return false };
    let length = have.len().max(need.len());
    have.resize(length, 0);
    need.resize(length, 0);
    have >= need
}

/// Whether an installed app at `version` is at least the signal's `version` (semantic versions).
pub fn app_version_at_least(have: &str, need: &str) -> bool {
    match (semver::Version::parse(have), semver::Version::parse(need)) {
        (Ok(have), Ok(need)) => have >= need,
        _ => version_at_least(have, need),
    }
}

/// The SHA-256 of a file, in lowercase hex.
pub fn sha256_file(path: &Path) -> io::Result<String> {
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
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Checks a downloaded installer against the signal (step 1 of the checks above).
pub fn check_installer(path: &Path, size: u64, sha256: &str) -> Result<(), Failure> {
    let actual = fs::metadata(path).map(|metadata| metadata.len()).unwrap_or(0);
    if actual != size {
        return Err(Failure::new("checksum_mismatch", format!("the installer is {actual} bytes, the signal says {size}")));
    }
    let digest = sha256_file(path).map_err(|e| Failure::new("checksum_mismatch", e.to_string()))?;
    if !digest.eq_ignore_ascii_case(sha256) {
        return Err(Failure::new("checksum_mismatch", format!("the installer's SHA-256 is {digest}")));
    }
    Ok(())
}

/// An HTTPS client builder, with the rustls provider the launcher uses (ring) installed first: the
/// launcher's reqwest has no provider of its own. Whichever part installs it first wins.
pub fn http_client() -> reqwest::ClientBuilder {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
}

/// Downloads `url` into `destination`, resuming a partial file with a Range request. Only
/// [`signal::allowed_url`] addresses are read, redirects included (`local`: the development
/// launcher's local test). `progress` hears the bytes so far and the total.
pub async fn download(url: &str, destination: &Path, size: u64, local: bool, mut progress: impl FnMut(u64, u64)) -> Result<(), Failure> {
    let failed = |message: String| Failure::new("download_failed", message);
    if !signal::allowed_url(url, local) {
        return Err(failed(format!("{url} is not an address the hand-over downloads from")));
    }
    if let Some(dir) = destination.parent() {
        fs::create_dir_all(dir).map_err(|e| failed(e.to_string()))?;
    }
    #[cfg(any(feature = "dev", test))]
    if let Some(source) = reqwest::Url::parse(url).ok().filter(|url| url.scheme() == "file").and_then(|url| url.to_file_path().ok()) {
        return copy_local(&source, destination, size, progress);
    }
    let mut have = fs::metadata(destination).map(|metadata| metadata.len()).unwrap_or(0);
    if have > size {
        let _ = fs::remove_file(destination);
        have = 0;
    }
    if have == size {
        progress(have, size);
        return Ok(());
    }
    let client = http_client()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(READ_TIMEOUT)
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() < 5 && signal::allowed_url(attempt.url().as_str(), local) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|e| failed(e.to_string()))?;
    let mut request = client.get(url);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut response = request.send().await.map_err(|e| failed(e.to_string()))?;
    let mut file = match response.status().as_u16() {
        206 if have > 0 => fs::OpenOptions::new().append(true).open(destination).map_err(|e| failed(e.to_string()))?,
        200 => {
            have = 0;
            fs::File::create(destination).map_err(|e| failed(e.to_string()))?
        }
        status => return Err(failed(format!("the download host answered {status}"))),
    };
    log::info!("Downloading the Alboria app from byte {have} of {size}.");
    progress(have, size);
    while let Some(chunk) = response.chunk().await.map_err(|e| failed(e.to_string()))? {
        have += chunk.len() as u64;
        if have > size {
            drop(file);
            let _ = fs::remove_file(destination);
            return Err(Failure::new("checksum_mismatch", "the installer is larger than the signal says"));
        }
        file.write_all(&chunk).map_err(|e| failed(e.to_string()))?;
        progress(have, size);
    }
    file.sync_all().map_err(|e| failed(e.to_string()))?;
    if have != size {
        return Err(failed(format!("the download stopped at byte {have} of {size}")));
    }
    Ok(())
}

/// The development launcher's `file://` installer: copied whole from this Mac, with the same size
/// rule as a download.
#[cfg(any(feature = "dev", test))]
fn copy_local(source: &Path, destination: &Path, size: u64, mut progress: impl FnMut(u64, u64)) -> Result<(), Failure> {
    let failed = |message: String| Failure::new("download_failed", message);
    let found = fs::metadata(source).map_err(|e| failed(format!("{}: {e}", source.display())))?.len();
    if found > size {
        return Err(Failure::new("checksum_mismatch", "the installer is larger than the signal says"));
    }
    log::info!("Copying the Alboria app's installer from {}.", source.display());
    progress(0, size);
    fs::copy(source, destination).map_err(|e| failed(e.to_string()))?;
    if found != size {
        return Err(failed(format!("the installer has {found} bytes of {size}")));
    }
    progress(size, size);
    Ok(())
}

/// Unpacks `zip` into an empty `staging` folder with `ditto`, and returns the app in it, which must
/// be its only entry and have the expected name (step 2 of the checks above).
pub fn unpack(zip: &Path, staging: &Path, identity: AppIdentity) -> Result<PathBuf, Failure> {
    let failed = |message: String| Failure::new("install_failed", message);
    let _ = fs::remove_dir_all(staging);
    fs::create_dir_all(staging).map_err(|e| failed(e.to_string()))?;
    if !succeeds(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(staging)) {
        return Err(failed("the installer could not be unpacked".into()));
    }
    let entries: Vec<_> = fs::read_dir(staging).map_err(|e| failed(e.to_string()))?.flatten().map(|entry| entry.file_name()).collect();
    if entries.len() != 1 || entries[0] != identity.bundle_name {
        return Err(Failure::new(
            "signature_invalid",
            format!("the installer must hold exactly {}, it holds {entries:?}", identity.bundle_name),
        ));
    }
    Ok(staging.join(identity.bundle_name))
}

/// Whether this user may create entries in `folder`.
fn writable(folder: &Path) -> bool {
    let Ok(path) = CString::new(folder.as_os_str().as_bytes()) else { return false };
    // SAFETY: `path` is a valid NUL-terminated string for the duration of the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// The folders the app may be installed in, in order: `/Applications`, then `~/Applications`.
pub fn application_folders() -> Vec<PathBuf> {
    let mut folders = vec![PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        folders.push(PathBuf::from(home).join("Applications"));
    }
    folders
}

/// The app where it is already installed, in the first of `folders` that has it.
pub fn installed(folders: &[PathBuf], identity: AppIdentity) -> Option<PathBuf> {
    folders.iter().map(|folder| folder.join(identity.bundle_name)).find(|app| app.is_dir())
}

/// Moves `app` to `destination`: a rename on the same volume; across volumes a copy with `ditto`,
/// then the source is removed.
fn move_app(app: &Path, destination: &Path) -> io::Result<()> {
    match fs::rename(app, destination) {
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
            let copied = Command::new("/usr/bin/ditto").arg(app).arg(destination).status()?;
            if !copied.success() {
                let _ = fs::remove_dir_all(destination);
                return Err(io::Error::other("ditto could not copy the app"));
            }
            fs::remove_dir_all(app)
        }
        Err(error) => Err(error),
    }
}

/// Installs the checked app `staged` into the first writable of `folders` (`~/Applications` is made
/// when it is the one), replacing an older copy there, which is first moved aside into `aside`
/// and put back if the install fails. Returns where the app now is.
pub fn install(staged: &Path, folders: &[PathBuf], aside: &Path, identity: AppIdentity) -> Result<PathBuf, Failure> {
    let failed = |message: String| Failure::new("install_failed", message);
    let folder = folders
        .iter()
        .find(|folder| {
            if !folder.exists() && folder.parent().is_some_and(writable) {
                let _ = fs::create_dir_all(folder);
            }
            folder.is_dir() && writable(folder)
        })
        .ok_or_else(|| failed("no Applications folder can be written".into()))?;
    let target = folder.join(identity.bundle_name);
    let old = aside.join(identity.bundle_name);
    let replacing = target.exists();
    if replacing {
        let _ = fs::remove_dir_all(&old);
        fs::create_dir_all(aside).map_err(|e| failed(e.to_string()))?;
        if let Err(error) = move_app(&target, &old) {
            return Err(Failure::new("app_too_old", format!("the installed app could not be replaced: {error}")));
        }
    }
    if let Err(error) = move_app(staged, &target) {
        if replacing {
            let _ = move_app(&old, &target);
        }
        return Err(failed(format!("{}: {error}", target.display())));
    }
    if replacing {
        let _ = fs::remove_dir_all(&old);
    }
    log::info!("The Alboria app is installed at {}.", target.display());
    Ok(target)
}

/// Starts the Alboria app with `open -a`, handing it `export` with `--import-from-azura` when given.
/// macOS passes the arguments only when the app is not running yet.
pub fn open_app(app: &Path, export: Option<&Path>) -> Result<(), Failure> {
    let mut open = Command::new("/usr/bin/open");
    open.arg("-a").arg(app);
    if let Some(export) = export {
        open.arg("--args").arg("--import-from-azura").arg(export);
    }
    let opened = open.status();
    match opened {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Failure::new("app_not_started", format!("open ended with {status}"))),
        Err(error) => Err(Failure::new("app_not_started", error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempFolder;

    const IDENTITY: AppIdentity = AppIdentity { bundle_id: "org.alboria.app.test", bundle_name: "Alboria (Test).app" };

    /// A minimal app bundle with `bundle_id` and `version`, signed ad hoc when `sign`.
    fn make_app(dir: &Path, name: &str, bundle_id: &str, version: &str, sign: bool) -> PathBuf {
        let app = dir.join(name);
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
                 <plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{bundle_id}</string>\
                 <key>CFBundleShortVersionString</key><string>{version}</string><key>CFBundleExecutable</key><string>stub</string>\
                 <key>CFBundlePackageType</key><string>APPL</string></dict></plist>\n"
            ),
        )
        .unwrap();
        let executable = app.join("Contents/MacOS/stub");
        fs::write(&executable, "#!/bin/sh\nexit 0\n").unwrap();
        Command::new("/bin/chmod").arg("755").arg(&executable).status().unwrap();
        if sign {
            assert!(Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).output().unwrap().status.success());
        }
        app
    }

    fn zip(dir: &Path, app: &Path) -> PathBuf {
        let zip = dir.join("installer.zip");
        assert!(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(app).arg(&zip).status().unwrap().success());
        zip
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(version_at_least("26.0", "26.0"));
        assert!(version_at_least("27.2.1", "26.0"));
        assert!(version_at_least("26.0.1", "26"));
        assert!(!version_at_least("15.7", "26.0"));
        assert!(!version_at_least("26.0", "26.0.1"));
        assert!(!version_at_least("beta", "26.0"));
        assert!(app_version_at_least("1.0.0", "1.0.0"));
        assert!(app_version_at_least("1.2.0", "1.0.0"));
        assert!(!app_version_at_least("1.0.0-test.1", "1.0.0"));
        assert!(!app_version_at_least("0.9", "1.0.0"));
        assert!(macos_version().is_some_and(|version| version_at_least(&version, "11")));
    }

    #[test]
    fn the_installer_must_match_the_signal_s_size_and_checksum() {
        let dir = TempFolder::new("handover-installer");
        let file = dir.join("Alboria.zip");
        fs::write(&file, b"abc").unwrap();
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256_file(&file).unwrap(), sha);
        assert!(check_installer(&file, 3, sha).is_ok());
        assert!(check_installer(&file, 3, &sha.to_uppercase()).is_ok());
        assert_eq!(check_installer(&file, 4, sha).unwrap_err().code, "checksum_mismatch");
        assert_eq!(check_installer(&file, 3, &"0".repeat(64)).unwrap_err().code, "checksum_mismatch");
    }

    #[test]
    fn the_zip_must_hold_exactly_the_expected_app() {
        let dir = TempFolder::new("handover-unpack");
        let made = TempFolder::new("handover-unpack-app");
        let app = make_app(&made, IDENTITY.bundle_name, IDENTITY.bundle_id, "1.0.0", true);
        let staging = dir.join("staging");
        let unpacked = unpack(&zip(&dir, &app), &staging, IDENTITY).unwrap();
        assert_eq!(unpacked, staging.join(IDENTITY.bundle_name));
        // Unpacked with its signature whole.
        assert!(check_signature(&unpacked, IDENTITY, &SignaturePolicy::AdHoc).is_ok());

        let other = TempFolder::new("handover-unpack-other");
        let wrong = make_app(&other, "Other.app", IDENTITY.bundle_id, "1.0.0", true);
        let zip_dir = TempFolder::new("handover-unpack-zip");
        assert_eq!(unpack(&zip(&zip_dir, &wrong), &staging, IDENTITY).unwrap_err().code, "signature_invalid");
        let not_a_zip = dir.join("plain.zip");
        fs::write(&not_a_zip, b"plain").unwrap();
        assert_eq!(unpack(&not_a_zip, &staging, IDENTITY).unwrap_err().code, "install_failed");
    }

    #[test]
    fn an_unsigned_or_ad_hoc_app_is_never_alboria_s() {
        let dir = TempFolder::new("handover-signature");
        let signed = make_app(&dir, "Signed.app", IDENTITY.bundle_id, "1.0.0", true);
        let unsigned_dir = TempFolder::new("handover-signature-unsigned");
        let unsigned = make_app(&unsigned_dir, "Unsigned.app", IDENTITY.bundle_id, "1.0.0", false);
        let alboria = SignaturePolicy::Alboria { team_id: "ABCDE12345".into() };
        // Ad hoc: a valid signature, but not Alboria's Developer ID.
        assert_eq!(check_signature(&signed, IDENTITY, &alboria).unwrap_err().code, "signature_invalid");
        assert_eq!(check_signature(&unsigned, IDENTITY, &alboria).unwrap_err().code, "signature_invalid");
        assert_eq!(check_signature(&unsigned, IDENTITY, &SignaturePolicy::AdHoc).unwrap_err().code, "signature_invalid");
        // No Team ID compiled in: everything is refused.
        let empty = SignaturePolicy::Alboria { team_id: String::new() };
        assert_eq!(check_signature(&signed, IDENTITY, &empty).unwrap_err().code, "signature_invalid");
        // Another bundle id is refused whatever the signature.
        let other = make_app(&dir, "Other.app", "com.example.other", "1.0.0", true);
        assert_eq!(check_signature(&other, IDENTITY, &SignaturePolicy::AdHoc).unwrap_err().code, "signature_invalid");
        assert_eq!(bundle_info(&signed), Some((IDENTITY.bundle_id.to_owned(), "1.0.0".to_owned())));
    }

    #[test]
    fn the_app_goes_to_the_first_writable_folder_and_replaces_an_older_one() {
        let dir = TempFolder::new("handover-install");
        let locked = dir.join("locked");
        fs::create_dir_all(&locked).unwrap();
        Command::new("/bin/chmod").arg("555").arg(&locked).status().unwrap();
        let home_apps = dir.join("home/Applications");
        fs::create_dir_all(dir.join("home")).unwrap();
        let folders = vec![locked.clone(), home_apps.clone()];
        let staging = TempFolder::new("handover-install-staging");
        let staged = make_app(&staging, IDENTITY.bundle_name, IDENTITY.bundle_id, "1.0.0", false);
        // The first folder cannot be written: the app goes to ~/Applications, made for it.
        let installed_at = install(&staged, &folders, &dir.join("aside"), IDENTITY).unwrap();
        assert_eq!(installed_at, home_apps.join(IDENTITY.bundle_name));
        assert_eq!(installed(&folders, IDENTITY), Some(installed_at.clone()));
        assert!(!staged.exists());
        // A newer one replaces it, and nothing is left aside.
        let newer = make_app(&staging, IDENTITY.bundle_name, IDENTITY.bundle_id, "1.1.0", false);
        install(&newer, &folders, &dir.join("aside"), IDENTITY).unwrap();
        assert_eq!(bundle_info(&installed_at).map(|(_, version)| version).as_deref(), Some("1.1.0"));
        assert!(!dir.join("aside").join(IDENTITY.bundle_name).exists());
        // No writable folder at all.
        let none = install(&staging.join("missing.app"), std::slice::from_ref(&locked), &dir.join("aside"), IDENTITY);
        assert_eq!(none.unwrap_err().code, "install_failed");
        Command::new("/bin/chmod").arg("755").arg(&locked).status().unwrap();
    }

    /// A download host on this computer for one test: it answers each request with `answer`,
    /// given the request's Range start, if any, and the request count so far.
    fn serve(answer: impl Fn(Option<u64>, usize) -> Vec<u8> + Send + 'static) -> String {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for (count, stream) in listener.incoming().flatten().enumerate() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut range = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        range = value.trim().trim_end_matches('-').parse().ok();
                    }
                }
                let mut stream = stream;
                let _ = stream.write_all(&answer(range, count));
            }
        });
        address
    }

    fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n", body.len()).into_bytes();
        out.extend_from_slice(body);
        out
    }

    const BODY: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

    fn fetch(url: &str, destination: &Path, size: u64) -> Result<(), Failure> {
        tauri::async_runtime::block_on(download(url, destination, size, true, |_, _| {}))
    }

    #[test]
    fn a_download_resumes_where_it_stopped() {
        let dir = TempFolder::new("handover-download");
        let host = serve(|range, _| match range {
            Some(start) => response("206 Partial Content", "", &BODY[start as usize..]),
            None => response("200 OK", "", BODY),
        });
        let file = dir.join("download/Alboria.zip");
        fetch(&format!("{host}/Alboria.zip"), &file, BODY.len() as u64).unwrap();
        assert_eq!(fs::read(&file).unwrap(), BODY);
        // Cut short, then resumed from where it stopped.
        fs::write(&file, &BODY[..10]).unwrap();
        let mut seen = Vec::new();
        tauri::async_runtime::block_on(download(&format!("{host}/Alboria.zip"), &file, BODY.len() as u64, true, |have, _| seen.push(have))).unwrap();
        assert_eq!(fs::read(&file).unwrap(), BODY);
        assert_eq!(seen.first(), Some(&10));
        // Already whole: nothing is asked.
        fetch("http://127.0.0.1:1/never", &file, BODY.len() as u64).unwrap();
    }

    #[test]
    fn a_host_that_ignores_the_range_sends_the_whole_file_again() {
        let dir = TempFolder::new("handover-download-whole");
        let host = serve(|_, _| response("200 OK", "", BODY));
        let file = dir.join("Alboria.zip");
        fs::write(&file, b"stale bytes").unwrap();
        fetch(&format!("{host}/Alboria.zip"), &file, BODY.len() as u64).unwrap();
        assert_eq!(fs::read(&file).unwrap(), BODY);
    }

    #[test]
    fn a_download_that_leaves_the_host_or_overruns_is_refused() {
        let dir = TempFolder::new("handover-download-refused");
        let file = dir.join("Alboria.zip");
        let away = serve(|_, _| response("302 Found", "Location: http://downloads.example.com/Alboria.zip\r\n", b""));
        assert_eq!(fetch(&format!("{away}/Alboria.zip"), &file, BODY.len() as u64).unwrap_err().code, "download_failed");
        let missing = serve(|_, _| response("404 Not Found", "", b""));
        assert_eq!(fetch(&format!("{missing}/Alboria.zip"), &file, BODY.len() as u64).unwrap_err().code, "download_failed");
        let larger = serve(|_, _| response("200 OK", "", BODY));
        assert_eq!(fetch(&format!("{larger}/Alboria.zip"), &file, 5).unwrap_err().code, "checksum_mismatch");
        assert!(!file.exists());
        // An address the hand-over never downloads from is refused before any request.
        let published_only = tauri::async_runtime::block_on(download("https://example.com/Alboria.zip", &file, 5, true, |_, _| {}));
        assert_eq!(published_only.unwrap_err().code, "download_failed");
        let local_refused = tauri::async_runtime::block_on(download(&format!("{larger}/Alboria.zip"), &file, 5, false, |_, _| {}));
        assert_eq!(local_refused.unwrap_err().code, "download_failed");
    }

    #[test]
    fn the_development_launcher_copies_a_file_installer() {
        let dir = TempFolder::new("handover-download-file");
        let source = dir.join("built/Alboria App.zip");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, BODY).unwrap();
        let url = reqwest::Url::from_file_path(&source).unwrap().to_string();
        let file = dir.join("download/Alboria.zip");
        let mut seen = Vec::new();
        tauri::async_runtime::block_on(download(&url, &file, BODY.len() as u64, true, |have, _| seen.push(have))).unwrap();
        assert_eq!(fs::read(&file).unwrap(), BODY);
        assert_eq!(seen.last(), Some(&(BODY.len() as u64)));
        // The size rule holds, and the published launcher never reads a file.
        let _ = fs::remove_file(&file);
        assert_eq!(tauri::async_runtime::block_on(download(&url, &file, 5, true, |_, _| {})).unwrap_err().code, "checksum_mismatch");
        assert_eq!(tauri::async_runtime::block_on(download(&url, &file, BODY.len() as u64 + 1, true, |_, _| {})).unwrap_err().code, "download_failed");
        assert_eq!(tauri::async_runtime::block_on(download(&url, &file, BODY.len() as u64, false, |_, _| {})).unwrap_err().code, "download_failed");
    }
}
