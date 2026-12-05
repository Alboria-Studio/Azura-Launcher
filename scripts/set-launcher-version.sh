#!/usr/bin/env bash
# Makes the checkout build a test build: sets the launcher's version from the release it carries
# (x.y.z) to a test build of that release (x.y.z-test.N) in the three files that hold it
# (src-tauri/tauri.conf.json, package.json, src-tauri/Cargo.toml) and in Cargo.lock's entry for the
# launcher, so scripts/release-launcher.sh then builds launcher x.y.z-test.N everywhere (the
# bundles, the updater's own version, the client string the online service reads).
#
# The Publish test build workflow runs it in each build machine's own checkout. Its change is
# never committed: the release branch keeps x.y.z, and the release itself is built from it as it is.
#
# Usage: scripts/set-launcher-version.sh <x.y.z-test.N>

set -euo pipefail

# On Windows (Git Bash) as a Windows path (pwd -W), which Node reads; elsewhere pwd answers.
readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && { pwd -W 2>/dev/null || pwd; })"
# shellcheck source=release-common.sh
source "${ROOT}/scripts/release-common.sh"

if (($# != 1)); then
  echo "Usage: scripts/set-launcher-version.sh <x.y.z-test.N>" >&2
  exit 1
fi
readonly WANTED="$1"

# Assigned before readonly so a failed check stops the script (set -e).
CURRENT="$(launcher_version)"
readonly CURRENT
if ! is_release_version "${CURRENT}"; then
  echo "The checkout carries ${CURRENT}, not a release (x.y.z): its version was already set." >&2
  exit 1
fi
if ! is_test_version "${WANTED}" || [[ "$(release_of "${WANTED}")" != "${CURRENT}" ]]; then
  echo "${WANTED} is no test build of ${CURRENT}: it must be ${CURRENT}-test.N." >&2
  exit 1
fi

# Replaces the one line that holds the launcher's version in each file, failing when a file does not
# have that line, so no file is left with the old version. In Cargo.lock it is the version line right
# after the launcher's name. Lines may end in CRLF (Git for Windows checks files out that way).
# shellcheck disable=SC2016 # JavaScript, not shell: its ${...} are template literals
node -e '
  const fs = require("fs");
  const [root, current, wanted] = process.argv.slice(1);
  const escaped = current.replace(/\./g, "\\.");
  const files = [
    ["src-tauri/tauri.conf.json", new RegExp(`^(\\s*"version": ")${escaped}(",?\\r?)$`, "m"), true],
    ["package.json", new RegExp(`^(\\s*"version": ")${escaped}(",?\\r?)$`, "m"), true],
    ["src-tauri/Cargo.toml", new RegExp(`^(version = ")${escaped}("\\r?)$`, "m"), true],
    ["src-tauri/Cargo.lock", new RegExp(`^(name = "azura-launcher"\\r?\\nversion = ")${escaped}("\\r?)$`, "m"), false],
  ];
  for (const [name, pattern, required] of files) {
    const path = `${root}/${name}`;
    if (!fs.existsSync(path) && !required) continue;
    const text = fs.readFileSync(path, "utf8");
    if (!pattern.test(text)) {
      console.error(`${name} has no version line for ${current}.`);
      process.exit(1);
    }
    fs.writeFileSync(path, text.replace(pattern, `$1${wanted}$2`));
  }
' "${ROOT}" "${CURRENT}" "${WANTED}"

# The three files must agree on the new version, as for any build.
if [[ "$(launcher_version)" != "${WANTED}" ]]; then
  echo "The version was not set to ${WANTED}." >&2
  exit 1
fi
echo "Launcher version set to ${WANTED} in this checkout (not to be committed)."
