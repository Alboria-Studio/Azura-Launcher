#!/usr/bin/env bash
# Downloads a player kit for a platform from Alboria's download host, checks its SHA-256 and unpacks
# it into kit/<platform>/, where scripts/release-launcher.sh bundles it.
#
# The kit is the one kit.toml pins, or, with --version, a published kit version read from its
# version file on the download host (kits/versions/<kit version>.toml, the same lines kit.toml
# takes, through scripts/kit-record.sh): the Publish test build workflow bundles its kit that way,
# without changing kit.toml. Kits are built from the private Azura runtime repository; see kit.toml.
#
# Usage: scripts/fetch-kit.sh [mac-arm64|linux-amd64|win-amd64] [--version <kit version>]
#        (the platform defaults to this machine's)

set -euo pipefail

readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=release-common.sh
source "${ROOT}/scripts/release-common.sh"

usage() {
  echo "Usage: scripts/fetch-kit.sh [mac-arm64|linux-amd64|win-amd64] [--version <kit version>]" >&2
  exit 1
}

platform=""
kit_version=""
while (($# > 0)); do
  case "$1" in
    --version)
      (($# >= 2)) || usage
      kit_version="$2"
      shift 2
      ;;
    -*) usage ;;
    *)
      [[ -z "${platform}" ]] || usage
      platform="$1"
      shift
      ;;
  esac
done
if [[ -z "${platform}" ]]; then
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) platform="mac-arm64" ;;
    Linux-x86_64) platform="linux-amd64" ;;
    MINGW64_NT*-x86_64 | MSYS_NT*-x86_64) platform="win-amd64" ;;
    *)
      echo "No kit for $(uname -s) $(uname -m)." >&2
      exit 1
      ;;
  esac
fi
readonly PLATFORM="${platform}" KIT_VERSION="${kit_version}"

mkdir -p "${ROOT}/kit"

# The lines that name the kit: kit.toml, or the published version file of KIT_VERSION.
if [[ -n "${KIT_VERSION}" ]]; then
  readonly SOURCE="${ROOT}/kit/.version-${PLATFORM}.toml"
  trap 'rm -f "${SOURCE}"' EXIT
  echo "==> Reading kit version ${KIT_VERSION}"
  "${ROOT}/scripts/kit-record.sh" "${KIT_VERSION}" "${SOURCE}"
else
  readonly SOURCE="${ROOT}/kit.toml"
fi

# A value of the kit's lines: the line `<key> = "<value>"` (the platforms' hashes are under [sha256]).
kit_value() {
  sed -n "s/^$1 = \"\\(.*\\)\"\$/\\1/p" "${SOURCE}" | head -n 1
}

readonly REVISION="$(kit_value revision)"
readonly EXPECTED="$(kit_value "${PLATFORM}")"
if [[ -z "${REVISION}" || -z "${EXPECTED}" ]]; then
  echo "$(basename "${SOURCE}") names no kit for ${PLATFORM}: pin one with the Pin kit workflow first." >&2
  exit 1
fi

readonly NAME="azura-kit-${PLATFORM}.tar.gz"
readonly ARCHIVE="${ROOT}/kit/${NAME}"
readonly DEST="${ROOT}/kit/${PLATFORM}"

echo "==> Downloading the ${PLATFORM} kit ${REVISION}"
curl -fsSL --retry 3 -o "${ARCHIVE}" "${DOWNLOADS_URL}/kits/${REVISION}/${NAME}"

if command -v sha256sum >/dev/null; then
  actual="$(sha256sum "${ARCHIVE}" | cut -d ' ' -f 1)"
else
  actual="$(shasum -a 256 "${ARCHIVE}" | cut -d ' ' -f 1)"
fi
if [[ "${actual}" != "${EXPECTED}" ]]; then
  echo "The kit's SHA-256 is ${actual}, not the ${EXPECTED} that $(basename "${SOURCE}") names." >&2
  rm -f "${ARCHIVE}"
  exit 1
fi

# The archive holds a kit/ folder; it becomes kit/<platform>/.
rm -rf "${DEST}" "${ROOT}/kit/.unpack-${PLATFORM}"
mkdir -p "${ROOT}/kit/.unpack-${PLATFORM}"
tar -xzf "${ARCHIVE}" -C "${ROOT}/kit/.unpack-${PLATFORM}"
mv "${ROOT}/kit/.unpack-${PLATFORM}/kit" "${DEST}"
rm -rf "${ROOT}/kit/.unpack-${PLATFORM}" "${ARCHIVE}"
echo "==> Kit in ${DEST}"
