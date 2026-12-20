use std::fs;
use std::path::Path;

/// Bundled resource with the license texts of the Rust crates, written by
/// scripts/generate-licenses.mjs before every `tauri build`.
const CRATE_LICENSES: &str = "licenses/rust-crates.txt";

fn main() {
  // tauri.conf.json bundles the crate licenses as a resource, and tauri_build fails when a resource
  // is missing. `tauri build` generates the real file first; a plain `cargo build` or `cargo test`
  // (tests, CI) does not, so it gets a placeholder that says how to generate the real one.
  if !Path::new(CRATE_LICENSES).exists() {
    fs::create_dir_all("licenses").expect("cannot create the licenses folder");
    fs::write(
      CRATE_LICENSES,
      "Crate licenses not generated: run `node scripts/generate-licenses.mjs` from the repository root.\n",
    )
    .expect("cannot write the crate licenses placeholder");
  }
  // tauri.<platform>.conf.json bundles the level images' upscaler (resources/upscaler/), made by
  // scripts/build-upscaler.sh before a published build. Without it (tests, CI, a quick local
  // build) the folder is left empty: the launcher then finds no upscaler and skips the step, and
  // the runtime softens the game's pictures instead.
  let platform = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
    Ok("macos") => "macos",
    Ok("windows") => "windows",
    _ => "linux",
  };
  let upscaler = Path::new("upscaler-build").join(platform);
  if !upscaler.exists() {
    fs::create_dir_all(&upscaler).expect("cannot create the upscaler folder");
  }
  tauri_build::build()
}
