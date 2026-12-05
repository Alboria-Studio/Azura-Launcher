#!/usr/bin/env bash
# Writes the kit.toml of a published kit version: kit.toml's own comment header, then the lines of
# the kit version's file on the download host (kits/versions/<kit version>.toml: version, revision
# and each archive's SHA-256), after checking that the file is for that version. It is the file the
# Pin kit workflow would write to pin that kit (release-tools' pin-kit.sh writes the same header and
# lines), so a launcher built with it records exactly the kit.toml a promotion would pin.
#
# The Publish test build workflow uses it for the kit record it publishes beside the launchers
# (launcher-v<version>/kit.toml), since a test build's kit is not the one the branch's kit.toml
# pins; scripts/fetch-kit.sh --version reads the kit from it.
#
# Usage: scripts/kit-record.sh <kit version> <output file>

set -euo pipefail

readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=release-common.sh
source "${ROOT}/scripts/release-common.sh"

if (($# != 2)); then
  echo "Usage: scripts/kit-record.sh <kit version> <output file>" >&2
  exit 1
fi
readonly KIT_VERSION="$1" OUTPUT="$2"

LINES="$(mktemp)"
readonly LINES
trap 'rm -f "${LINES}"' EXIT
curl -fsSL --retry 3 -o "${LINES}" "${DOWNLOADS_URL}/kits/versions/${KIT_VERSION}.toml"
published="$(sed -n 's/^version = "\([^"]*\)".*$/\1/p' "${LINES}" | head -n 1)"
if [[ "${published}" != "${KIT_VERSION}" ]]; then
  echo "kits/versions/${KIT_VERSION}.toml is for version '${published}'." >&2
  exit 1
fi

mkdir -p "$(dirname "${OUTPUT}")"
{ grep '^#' "${ROOT}/kit.toml" || true; cat "${LINES}"; } > "${OUTPUT}"
