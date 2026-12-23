# shellcheck shell=bash
# Shared by the release scripts (sourced, not run): the launcher's version, its notes, and where a
# version's files are downloaded from.
#
# Publishing is not done here: the Release and Publish test build workflows hand the launchers
# these scripts build to Alboria-Studio/release-tools, which publishes them to Alboria's download
# host, updates.alboria.org (the Cloudflare R2 bucket azura-updates, public only through that
# domain), with Azura's paths:
#   launcher-v<version>/                    each version's files (releases and test builds alike)
#   latest/                                 the newest release's installers with fixed names
#   launcher-updates/latest.json            the release channel's manifest
#   launcher-updates/testing/latest.json    the testing channel's manifest
# The updater endpoint in src-tauri/tauri.conf.json points at the release manifest; the workflows
# name the same paths when they call release-tools, so change them together.
#
# Versions: a release is x.y.z; a test build of the coming release x.y.z is x.y.z-test.N, and shows
# that release's CHANGELOG section as its notes. The branch always carries x.y.z: a test build's
# version is set only in the checkout it is built from (scripts/set-launcher-version.sh).
#
# Written for bash 3.2 and later (macOS' own bash, the runners' bash 5 and Git Bash on Windows).

# The repository's root, unless the script that sources this file has set it already. On Windows
# (Git Bash) as a Windows path (pwd -W), which Node reads; elsewhere pwd answers.
: "${ROOT:=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && { pwd -W 2>/dev/null || pwd; })}"

# The download host. AZURA_DOWNLOADS_URL points the scripts at another one (a local server in the
# tests); releases always use updates.alboria.org.
readonly DOWNLOADS_URL="${AZURA_DOWNLOADS_URL:-https://updates.alboria.org}"
# A version's files are under <FILES_PREFIX><version>/, release-tools' files_prefix.
readonly FILES_PREFIX="launcher-v"

readonly RELEASE_VERSION_PATTERN='^[0-9]+\.[0-9]+\.[0-9]+$'
readonly TEST_VERSION_PATTERN='^[0-9]+\.[0-9]+\.[0-9]+-test\.[1-9][0-9]*$'

# Succeeds for a release version (x.y.z).
is_release_version() {
  [[ "$1" =~ ${RELEASE_VERSION_PATTERN} ]]
}

# Succeeds for a test build version (x.y.z-test.N, N from 1).
is_test_version() {
  [[ "$1" =~ ${TEST_VERSION_PATTERN} ]]
}

# Prints the release a version belongs to: 0.7.5 for 0.7.5 and for 0.7.5-test.3.
release_of() {
  printf '%s' "${1%%-*}"
}

# Prints a JSON field of a file with Node, which the launcher already requires.
json_field() {
  node -e 'process.stdout.write(String(require(process.argv[1])[process.argv[2]]))' "$1" "$2"
}

# Prints the launcher's version after checking that tauri.conf.json, package.json and Cargo.toml
# agree and that it is a release (x.y.z) or a test build (x.y.z-test.N).
launcher_version() {
  local version package_version cargo_version
  version="$(json_field "${ROOT}/src-tauri/tauri.conf.json" version)"
  package_version="$(json_field "${ROOT}/package.json" version)"
  # The first `version = "..."` line, [package]'s; whatever follows its closing quote (a CR, in a
  # checkout with Windows line endings) is not part of it.
  cargo_version="$(sed -n 's/^version = "\([^"]*\)".*$/\1/p' "${ROOT}/src-tauri/Cargo.toml" | head -n 1)"
  if [[ "${version}" != "${package_version}" || "${version}" != "${cargo_version}" ]]; then
    echo "Versions differ: tauri.conf.json ${version}, package.json ${package_version}, Cargo.toml ${cargo_version}. Bump all three to the same version." >&2
    return 1
  fi
  if ! is_release_version "${version}" && ! is_test_version "${version}"; then
    echo "The launcher version must be x.y.z (or x.y.z-test.N in a test build), not '${version}'." >&2
    return 1
  fi
  printf '%s' "${version}"
}

# Prints the list items of a version's section of CHANGELOG.md, as the launcher shows them
# (src-tauri/src/release_notes.rs reads the same file); fails when the section is missing or empty.
# A test build shows its release's section (## 0.7.5 for 0.7.5-test.3): the changelog has no
# section per test build.
release_notes() {
  local version notes
  version="$(release_of "$1")"
  notes="$(awk -v heading="## ${version}" '
    $0 == heading { inside = 1; next }
    inside && /^## / { exit }
    inside && /^- / { print; next }
    inside && /^  [^ ]/ { sub(/^ +/, "  "); print }
  ' "${ROOT}/CHANGELOG.md")"
  if [[ -z "${notes}" ]]; then
    echo "CHANGELOG.md has no notes for version ${version}: add its section first." >&2
    return 1
  fi
  printf '%s\n' "${notes}"
}

# The updater's names for the platforms a launcher is built for ({os}-{arch}, the keys of
# latest.json).
# shellcheck disable=SC2034 # read by sign-launcher.sh
readonly UPDATER_PLATFORMS=(darwin-aarch64 linux-x86_64 windows-x86_64)

# Prints the name of a version's update archive for one of them: what an installed launcher
# downloads to update itself, and the file that is signed. On Linux and Windows it is also what
# players download; on macOS they download the .dmg (mac_download).
update_archive() {
  case "$1" in
    darwin-aarch64) printf 'Azura-Launcher_%s_aarch64.app.tar.gz' "$2" ;;
    linux-x86_64) printf 'Azura-Launcher_%s_amd64.AppImage' "$2" ;;
    windows-x86_64) printf 'Azura-Launcher_%s_x64-setup.exe' "$2" ;;
    *)
      echo "No launcher is built for '$1'." >&2
      return 1
      ;;
  esac
}

# Prints the name of a version's disk image, macOS' download.
mac_download() {
  printf 'Azura-Launcher_%s_aarch64.dmg' "$1"
}

# Where a version's files are downloaded from (the base of the URLs in its manifest entries).
version_download_url() {
  printf '%s/%s%s' "${DOWNLOADS_URL}" "${FILES_PREFIX}" "$1"
}
