#!/usr/bin/env bash
# Signs the launchers scripts/release-launcher.sh built, for the updater, and writes each platform's
# manifest entry. It is the only step that sees the update signing key: installed launchers accept
# nothing signed with another one, so the key cannot be replaced if it leaks. The build runs the
# code of hundreds of packages and never gets it; here, in a job of its own (Release and Publish
# test build), the only code besides this repository's is Tauri's command line, at the version and
# hash package-lock.json has (npm ci --ignore-scripts).
#
# What it signs is what a player's launcher downloads to update itself, and the signature is apart
# from the file, which does not change: on macOS the .app.tar.gz (the .dmg is only downloaded by
# hand and has none), on Linux the AppImage, on Windows the installer. One machine signs them all,
# whatever its own system.
#
# Steps, over the folder's files (nothing in it is run, only read):
#   1. refuse any file that is not one a build of that version leaves, so nothing else is published;
#   2. sign the update archive of each platform that is there (one that did not build is left out);
#   3. check each signature with the public key the launchers carry (scripts/verify-update-signature.mjs);
#   4. write latest-<platform>.json (signature and archive URL), which release-tools merges into
#      the channel's latest.json.
#
# Environment:
#   TAURI_SIGNING_PRIVATE_KEY           path to the private key (or its contents)
#   TAURI_SIGNING_PRIVATE_KEY_PASSWORD  its password
#   AZURA_UPDATE_BASE_URL               optional: base URL of the archives in the manifest entry, for
#                                       testing with a local server (default: the version's folder on
#                                       the download host)
#
# Usage: scripts/sign-launcher.sh <version> [<folder>]   (default: dist/<version>)

set -euo pipefail

# On Windows (Git Bash) as a Windows path (pwd -W), which Node reads; elsewhere pwd answers.
readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && { pwd -W 2>/dev/null || pwd; })"
# shellcheck source=release-common.sh
source "${ROOT}/scripts/release-common.sh"

if (($# < 1 || $# > 2)); then
  echo "Usage: scripts/sign-launcher.sh <version> [<folder>]" >&2
  exit 1
fi
readonly VERSION="$1"
readonly DIST="${2:-${ROOT}/dist/${VERSION}}"

if ! is_release_version "${VERSION}" && ! is_test_version "${VERSION}"; then
  echo "The version must be x.y.z or x.y.z-test.N, not '${VERSION}'." >&2
  exit 1
fi
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  echo "TAURI_SIGNING_PRIVATE_KEY is not set. See the comment at the top of this script." >&2
  exit 1
fi
# The key and its password leave the environment here, so of the programs below only the signer
# gets them. Without a password the signer asks for it.
SIGNER_ENV=()
if [[ -n "${TAURI_SIGNING_PRIVATE_KEY_PASSWORD+set}" ]]; then
  SIGNER_ENV+=("TAURI_SIGNING_PRIVATE_KEY_PASSWORD=${TAURI_SIGNING_PRIVATE_KEY_PASSWORD}")
fi
if [[ -f "${TAURI_SIGNING_PRIVATE_KEY}" ]]; then
  SIGNER_ENV+=("TAURI_SIGNING_PRIVATE_KEY=$(cat "${TAURI_SIGNING_PRIVATE_KEY}")")
else
  SIGNER_ENV+=("TAURI_SIGNING_PRIVATE_KEY=${TAURI_SIGNING_PRIVATE_KEY}")
fi
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD

# The installed CLI itself, not npx, which would download one when it is missing.
readonly TAURI_CLI="${ROOT}/node_modules/@tauri-apps/cli/tauri.js"
if [[ ! -f "${TAURI_CLI}" ]]; then
  echo "Tauri's command line is not installed: run npm ci --ignore-scripts." >&2
  exit 1
fi
if [[ ! -d "${DIST}" ]]; then
  echo "No folder ${DIST} to sign: build the launcher with scripts/release-launcher.sh." >&2
  exit 1
fi

# Signs one file. The variables are set in a subshell, never as arguments, which other programs of
# the machine could read. --app-version writes the version in the signature, as `tauri build` does,
# so an old archive cannot be passed off as a newer version. The signer prints the signature, which
# the log does not need; its errors do show.
sign() (
  export "${SIGNER_ENV[@]}"
  exec node "${TAURI_CLI}" signer sign --app-version "${VERSION}" "$1" >/dev/null
)

# Every name a build of this version leaves, and those of an earlier signing, which are made again.
# Any other file means the build did something it should not.
EXPECTED=("$(mac_download "${VERSION}")")
for platform in "${UPDATER_PLATFORMS[@]}"; do
  archive="$(update_archive "${platform}" "${VERSION}")"
  EXPECTED+=("${archive}" "${archive}.sig" "latest-${platform}.json")
done
while IFS= read -r file; do
  known=false
  for expected in "${EXPECTED[@]}"; do
    [[ "${file}" != "${DIST}/${expected}" ]] || known=true
  done
  if [[ "${known}" != true || ! -f "${file}" || -L "${file}" ]]; then
    echo "Unexpected ${file}: not a file of launcher ${VERSION}. Nothing is signed." >&2
    exit 1
  fi
done < <(find "${DIST}" -mindepth 1)

readonly BASE_URL="${AZURA_UPDATE_BASE_URL:-$(version_download_url "${VERSION}")}"
signed=0
for platform in "${UPDATER_PLATFORMS[@]}"; do
  archive="$(update_archive "${platform}" "${VERSION}")"
  rm -f "${DIST:?}/${archive}.sig" "${DIST:?}/latest-${platform}.json"
  if [[ ! -f "${DIST}/${archive}" ]]; then
    echo "==> No ${archive}: ${platform} is left out"
    continue
  fi
  echo "==> Signing ${archive}"
  sign "${DIST}/${archive}"
  node "${ROOT}/scripts/verify-update-signature.mjs" "${ROOT}/src-tauri/tauri.conf.json" \
    "${DIST}/${archive}" "${DIST}/${archive}.sig" "${VERSION}"
  echo "==> Writing latest-${platform}.json"
  node -e '
    const fs = require("fs");
    const [file, platform, url, sigFile] = process.argv.slice(1);
    const entry = { [platform]: { signature: fs.readFileSync(sigFile, "utf8").trim(), url } };
    fs.writeFileSync(file, JSON.stringify(entry, null, 2) + "\n");
  ' "${DIST}/latest-${platform}.json" "${platform}" "${BASE_URL}/${archive}" "${DIST}/${archive}.sig"
  signed=$((signed + 1))
done

if ((signed == 0)); then
  echo "No update archive of ${VERSION} in ${DIST}: no platform was built." >&2
  exit 1
fi
echo "==> Done. ${signed} signed in ${DIST}/"
