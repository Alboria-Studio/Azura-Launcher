#!/usr/bin/env bash
# Prepares the level images' upscaler that ships with the launcher (src-tauri/src/level_images.rs)
# in src-tauri/upscaler-build/, which tauri.<platform>.conf.json bundles as resources/upscaler/.
#
# - macOS: converts Real-ESRGAN x4plus to Core ML (upscaler/convert_coreml.py, in a uv virtual
#   environment with PyTorch and coremltools), compiles it with Xcode's coremlcompiler and builds
#   the azura-upscale helper (upscaler/macos/azura-upscale.swift).
# - Linux and Windows: unpacks the author's realesrgan-ncnn-vulkan for the platform, with its
#   x4plus model files only.
#
# Every download is pinned by its SHA-256 (the releases publish none; these are the files as
# downloaded on 2026-12-16) and kept in src-tauri/upscaler-build/downloads/, so a
# second build downloads nothing. Nothing here is the player's game: the upscaler only meets their
# pictures on their own machine.
#
# Usage: scripts/build-upscaler.sh [macos|linux|windows]   (default: this machine's platform)

set -euo pipefail

readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
readonly OUT="${ROOT}/src-tauri/upscaler-build"
readonly DOWNLOADS="${OUT}/downloads"

# Real-ESRGAN's own releases (github.com/xinntao/Real-ESRGAN), BSD-3-Clause; see
# THIRD_PARTY_NOTICES.md for the weights.
readonly WEIGHTS_URL="https://github.com/xinntao/Real-ESRGAN/releases/download/v0.1.0/RealESRGAN_x4plus.pth"
readonly WEIGHTS_SHA256="4fa0d38905f75ac06eb49a7951b426670021be3018265fd191d2125df9d682f1"
readonly NCNN_RELEASE="https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0"
readonly NCNN_LINUX_ZIP="realesrgan-ncnn-vulkan-20220424-ubuntu.zip"
readonly NCNN_LINUX_SHA256="e5aa6eb131234b87c0c51f82b89390f5e3e642b7b70f2b9bbe95b6a285a40c96"
readonly NCNN_WINDOWS_ZIP="realesrgan-ncnn-vulkan-20220424-windows.zip"
readonly NCNN_WINDOWS_SHA256="abc02804e17982a3be33675e4d471e91ea374e65b70167abc09e31acb412802d"

# The Python and packages of the conversion, pinned for a repeatable model.
readonly CONVERT_PYTHON="3.12"
# torch 2.7.0 is the newest coremltools 9.0 is tested with.
readonly CONVERT_PACKAGES=("torch==2.7.0" "coremltools==9.0" "numpy==2.5.5")

platform="${1:-}"
if [[ -z "${platform}" ]]; then
  case "$(uname -s)" in
    Darwin) platform=macos ;;
    Linux) platform=linux ;;
    MINGW* | MSYS* | CYGWIN*) platform=windows ;;
    *) echo "unknown platform $(uname -s)" >&2; exit 2 ;;
  esac
fi

sha256() {
  if command -v shasum >/dev/null; then shasum -a 256 "$1" | cut -d' ' -f1; else sha256sum "$1" | cut -d' ' -f1; fi
}

# Unpacks the zip $1 into the folder $2. Git Bash on Windows has no unzip, so there it falls back
# to 7-Zip and then to PowerShell's Expand-Archive.
unpack_zip() {
  if command -v unzip >/dev/null; then
    unzip -q "$1" -d "$2"
  elif command -v 7z >/dev/null; then
    7z x -y -bd -o"$2" "$1" >/dev/null
  elif command -v powershell >/dev/null; then
    powershell -NoProfile -Command "Expand-Archive -LiteralPath '$(cygpath -w "$1")' -DestinationPath '$(cygpath -w "$2")' -Force"
  else
    echo "no program to unpack $1 (unzip, 7z or PowerShell)" >&2
    exit 1
  fi
}

# Downloads $1 into downloads/$2 unless it is there, and checks it against the SHA-256 $3.
fetch() {
  local url="$1" name="$2" expected="$3" file="${DOWNLOADS}/$2"
  if [[ -z "${expected}" ]]; then
    echo "no SHA-256 is pinned for ${name}" >&2
    exit 1
  fi
  mkdir -p "${DOWNLOADS}"
  if [[ ! -f "${file}" ]]; then
    echo "==> Downloading ${name}"
    curl --fail --location --silent --show-error --output "${file}.partial" "${url}"
    mv "${file}.partial" "${file}"
  fi
  local actual
  actual="$(sha256 "${file}")"
  if [[ "${actual}" != "${expected}" ]]; then
    echo "${name} has SHA-256 ${actual}, not ${expected}" >&2
    exit 1
  fi
}

stage="${OUT}/${platform}"
rm -rf "${stage}"
mkdir -p "${stage}"

case "${platform}" in
  macos)
    fetch "${WEIGHTS_URL}" "RealESRGAN_x4plus.pth" "${WEIGHTS_SHA256}"
    venv="${OUT}/convert-venv"
    if [[ ! -x "${venv}/bin/python" ]]; then
      echo "==> Making the conversion environment (Python ${CONVERT_PYTHON})"
      uv venv --quiet --python "${CONVERT_PYTHON}" "${venv}"
      uv pip install --quiet --python "${venv}/bin/python" "${CONVERT_PACKAGES[@]}"
    fi
    echo "==> Converting x4plus to Core ML"
    "${venv}/bin/python" "${ROOT}/upscaler/convert_coreml.py" "${DOWNLOADS}/RealESRGAN_x4plus.pth" "${OUT}/RealESRGAN_x4plus.mlpackage"
    echo "==> Compiling the Core ML model"
    xcrun coremlcompiler compile "${OUT}/RealESRGAN_x4plus.mlpackage" "${stage}"
    rm -rf "${OUT}/RealESRGAN_x4plus.mlpackage"
    echo "==> Building azura-upscale"
    xcrun swiftc -O -target arm64-apple-macos13 "${ROOT}/upscaler/macos/azura-upscale.swift" -o "${stage}/azura-upscale"
    ;;
  linux | windows)
    if [[ "${platform}" == linux ]]; then zip="${NCNN_LINUX_ZIP}" hash="${NCNN_LINUX_SHA256}"; else zip="${NCNN_WINDOWS_ZIP}" hash="${NCNN_WINDOWS_SHA256}"; fi
    fetch "${NCNN_RELEASE}/${zip}" "${zip}" "${hash}"
    unpack="${OUT}/unpack"
    rm -rf "${unpack}"
    mkdir -p "${unpack}"
    unpack_zip "${DOWNLOADS}/${zip}" "${unpack}"
    program="realesrgan-ncnn-vulkan"
    [[ "${platform}" == windows ]] && program="realesrgan-ncnn-vulkan.exe"
    found="$(find "${unpack}" -name "${program}" -type f | head -n 1)"
    [[ -n "${found}" ]] || { echo "${zip} has no ${program}" >&2; exit 1; }
    cp "${found}" "${stage}/${program}"
    chmod +x "${stage}/${program}"
    # The Windows program loads Microsoft's OpenMP runtime, which the author's package carries
    # beside it. Only that one: the package also has its debug build (vcomp140d.dll), which the
    # program does not load and Microsoft does not allow to be redistributed.
    if [[ "${platform}" == windows ]]; then
      cp "$(dirname "${found}")/vcomp140.dll" "${stage}/"
    fi
    mkdir -p "${stage}/models"
    cp "$(dirname "${found}")/models/realesrgan-x4plus.param" "$(dirname "${found}")/models/realesrgan-x4plus.bin" "${stage}/models/"
    rm -rf "${unpack}"
    ;;
  *)
    echo "Usage: scripts/build-upscaler.sh [macos|linux|windows]" >&2
    exit 2
    ;;
esac

echo "==> Upscaler ready in ${stage}"
