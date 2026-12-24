//! Helpers shared by the unit tests.

use std::ops::Deref;
use std::path::{Path, PathBuf};

/// An empty folder under the system temp directory, removed with its contents when dropped, so
/// tests leave nothing behind even when they fail.
pub struct TempFolder(PathBuf);

use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_COUNTER: AtomicUsize = AtomicUsize::new(1);

impl TempFolder {
    /// Creates the folder; `name` keeps it unique among the tests of one run.
    pub fn new(name: &str) -> Self {
        let count = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("azura-test-{}-{count}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("cannot create a temp folder");
        Self(dir)
    }
}

impl Deref for TempFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The key in the example saves' `identity.toml`, which no copy of a save may ever hold.
pub const EXAMPLE_KEY: &str = "00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee";

fn write(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// The player's files of an example save, made up here: `mark` tells one save from another, and
/// `by_seat` adds the runtime's folders by seat to those by gamertag that versions up to 0.8.1 have.
pub fn example_files(mark: &str, by_seat: bool) -> Vec<(String, String)> {
    let content = "B13EBABEBABEBABE/4D5308AB";
    let mut files = vec![
        ("4D5308AB/profile/Anya Test/63E83FFF".to_owned(), format!("{mark} chapters")),
        ("4D5308AB/profile/Anya Test/63E83FFE".to_owned(), String::new()),
        ("4D5308AB/profile/Anya Test (1)/63E83FFF".to_owned(), format!("{mark} guest")),
        (format!("{content}/00000001/PlayerStorage.dat/PlayerStorage.dat"), format!("{mark} level")),
        (format!("{content}/00000001/GearsCheckpoint/GearsCheckpoint0.sav"), format!("{mark} checkpoint")),
        (format!("{content}/00000001/GearsCheckpoint/GearsCheckpoint1.sav"), String::new()),
        (format!("{content}/Headers/00000001/PlayerStorage.dat.header"), "header".to_owned()),
        (format!("{content}/Headers/00000001/GearsCheckpoint.header"), "header".to_owned()),
        ("achievements/4D5308AB.toml".to_owned(), format!("# {mark}\n[unlocked.5]\nfiletime = 1\n")),
        ("achievements/4D5308AB-raams-shadow.txt".to_owned(), format!("{mark} counts")),
        ("finds/4D5308AB.toml".to_owned(), format!("# {mark} finds\n")),
    ];
    if by_seat {
        files.push(("4D5308AB/player/1/63E83FFF".to_owned(), format!("{mark} chapters")));
        files.push(("4D5308AB/player/2/63E83FFF".to_owned(), format!("{mark} guest")));
    }
    files.sort();
    files
}

/// Writes `example_files` in `dir`, and beside them everything a saves folder holds that is not the
/// save's: the identity, a pack, the cache, another player's save and the runtime's own copies.
pub fn example_save(dir: &Path, mark: &str, by_seat: bool) {
    for (path, text) in example_files(mark, by_seat) {
        write(dir, &path, &text);
    }
    let identity = format!("xuid = \"E0007A75AC144039\"\nkey_seed = \"{EXAMPLE_KEY}\"\n");
    for name in ["identity.toml", "identity.toml.bad", "4D5308AB/profile/identity.toml"] {
        write(dir, name, &identity);
    }
    write(dir, "0000000000000000/4D5308AB/00000002/RAAM/spa.bin", "a pack");
    write(dir, "cache/shaders/1.bin", "cache");
    write(dir, "achievements/OTHER.toml", "another game");
    write(dir, "players/2/achievements/4D5308AB.toml", "# another player");
    write(dir, "4D5308AB/profile/.DS_Store", "Finder");
    write(dir, "azura-save/save.toml", "format = 1\n");
    write(dir, "azura-save/checks.toml", "# end\n");
    write(dir, "azura-save/good/abc", "a good copy");
    write(dir, "azura-save/damaged/abc", "set aside");
}

/// The text of the file at `path`. Windows does not let a file be read while another handle has it locked,
/// as a game has its lock file: that one is only said to be there.
fn text_of(path: &Path) -> String {
    const ERROR_LOCK_VIOLATION: i32 = 33;
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if cfg!(windows) && error.raw_os_error() == Some(ERROR_LOCK_VIOLATION) => "(locked)".into(),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// Every file under `dir` with its text, sorted.
pub fn files_in(dir: &Path) -> Vec<(String, String)> {
    fn add(dir: &Path, prefix: &str, files: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                add(&entry.path(), &format!("{path}/"), files);
            } else {
                files.push((path, text_of(&entry.path())));
            }
        }
    }
    let mut files = Vec::new();
    add(dir, "", &mut files);
    files.sort();
    files
}
