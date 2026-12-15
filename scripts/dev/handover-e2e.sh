#!/usr/bin/env bash
# The hand-over to the Alboria app, end to end on this Mac, with a stand-in for the development app.
# A development tool: nothing here is part of a player build.
#
# It builds a development launcher with its own name and bundle identifier
# ("Azura (DEV handover test)", com.gears3azura.launcher.handovertest, from handover-test.conf.json
# on top of tauri.dev.conf.json), so its data folder is apart from Azura (DEV)'s and a test never
# touches a real install. The development launcher reads its signal from its data folder
# (handover/signal/handover.json and .sig), signed with the development key whose public half is
# src-tauri/keys/handover-dev.pub, takes a file:// installer and accepts an app signed ad hoc.
#
# The signal is signed with the development key's private half, read from the Keychain at run time
# (services alboria-handover-dev-key and alboria-handover-dev-key-password) and handed to
# `tauri signer sign` through its environment only: it is never printed or written to a file.
#
# Steps:
#   build                   builds the test launcher and copies it into the work folder (the
#                           hand-over moves that copy to the Trash);
#   signal [app]            writes and signs the signal, automatic from yesterday, with a zip of
#                           the stand-in app (handover-stub-app.sh) as its installer;
#   signal closed           writes and signs a signal that opens nothing;
#   mode <mode>             tells the stand-in app how to end: done (default), failed, cancelled
#                           or silent (writes nothing);
#   result <status>         writes result.json as the app would (a late done, for instance);
#   open                    starts the test launcher from the work folder;
#   quit                    quits it;
#   status                  prints the test launcher's hand-over state, the stand-in's log and the
#                           result file;
#   clean                   removes everything the test made: the work folder, the test launcher's
#                           data folder, the installed stand-in app and the test launcher in the
#                           Trash.
#
# Usage: scripts/dev/handover-e2e.sh <command> [arguments]

set -euo pipefail

readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
readonly WORK="${HANDOVER_E2E_DIR:-${TMPDIR:-/tmp}/azura-handover-e2e}"
readonly LAUNCHER_NAME="Azura (DEV handover test)"
readonly IDENTIFIER="com.gears3azura.launcher.handovertest"
readonly DATA="${HOME}/Library/Application Support/${IDENTIFIER}"
readonly SIGNAL_DIR="${DATA}/handover/signal"
readonly KEY_FILE="${ROOT}/src-tauri/keys/handover-dev.pub"
readonly STUB_ID="org.alboria.app.dev"
readonly STUB_NAME="Alboria App (DEV).app"

usage() {
  sed -n '16,33p' "${BASH_SOURCE[0]}" >&2
  exit 2
}

# The stand-in app, only when the bundle at $1 is ours: the development bundle id and the stub's
# executable. A real Alboria App (DEV).app is never touched.
is_stub() {
  [[ -d "$1" ]] &&
    [[ "$(plutil -extract CFBundleIdentifier raw -o - "$1/Contents/Info.plist" 2>/dev/null)" == "${STUB_ID}" ]] &&
    [[ -f "$1/Contents/MacOS/alboria-stub" ]]
}

# Signs $1 with the development key from the Keychain, through the signer's environment only.
sign() {
  (
    cd "${ROOT}"
    TAURI_SIGNING_PRIVATE_KEY="$(security find-generic-password -s alboria-handover-dev-key -w)" \
      TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(security find-generic-password -s alboria-handover-dev-key-password -w)" \
      npx tauri signer sign "$1" >/dev/null
  )
}

build() {
  [[ -s "${KEY_FILE}" ]] || { echo "${KEY_FILE} is empty: the development key's public half is missing." >&2; exit 1; }
  mkdir -p "${WORK}"
  echo "==> Building ${LAUNCHER_NAME}"
  (cd "${ROOT}" && npx tauri build --bundles app \
    --config src-tauri/tauri.dev.conf.json --config scripts/dev/handover-test.conf.json --features dev)
  rm -rf "${WORK}/${LAUNCHER_NAME}.app"
  ditto "${ROOT}/src-tauri/target/release/bundle/macos/${LAUNCHER_NAME}.app" "${WORK}/${LAUNCHER_NAME}.app"
  echo "==> ${WORK}/${LAUNCHER_NAME}.app"
}

# The stand-in app, zipped as the real installer is (one .app at the top of the zip).
stub_zip() {
  rm -rf "${WORK}/stub" "${WORK}/Alboria App.zip"
  "${ROOT}/scripts/dev/handover-stub-app.sh" "${WORK}/stub" >/dev/null
  (cd "${WORK}/stub" && ditto -c -k --keepParent "${STUB_NAME}" "${WORK}/Alboria App.zip")
}

signal() {
  local step="${1:-app}" json
  mkdir -p "${WORK}" "${SIGNAL_DIR}"
  if [[ "${step}" == "closed" ]]; then
    json='{"format":1}'
  else
    [[ "${step}" == "app" ]] || usage
    stub_zip
    local size sha yesterday url
    size="$(stat -f %z "${WORK}/Alboria App.zip")"
    sha="$(shasum -a 256 "${WORK}/Alboria App.zip" | cut -d' ' -f1)"
    yesterday="$(date -u -v-1d +%Y-%m-%d)"
    url="file://${WORK// /%20}/Alboria%20App.zip"
    json="$(printf '{"format":1,"app":{"open":true,"automatic_from":"%s","min_macos":"13.0","installer":{"url":"%s","size":%s,"sha256":"%s","version":"1.0.0"}}}' \
      "${yesterday}" "${url}" "${size}" "${sha}")"
  fi
  echo "${json}" > "${SIGNAL_DIR}/handover.json"
  rm -f "${SIGNAL_DIR}/handover.json.sig"
  sign "${SIGNAL_DIR}/handover.json"
  echo "==> Signal (${step}):"
  cat "${SIGNAL_DIR}/handover.json"
}

mode() {
  case "$1" in done | failed | cancelled | silent) ;; *) usage ;; esac
  mkdir -p "${DATA}"
  echo "$1" > "${DATA}/handover-stub-mode"
}

result() {
  local step="app" status="$1"
  mkdir -p "${DATA}/handover"
  printf '{"format":1,"step":"%s","status":"%s","updated_at":"%s","app_version":"stub"}\n' \
    "${step}" "${status}" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "${DATA}/handover/result.json.tmp"
  mv -f "${DATA}/handover/result.json.tmp" "${DATA}/handover/result.json"
}

# Quits the test launcher, found by its executable's path (a fixed string, not a pattern), and
# waits until it has gone.
quit_launcher() {
  local pids
  pids="$(ps -axo pid=,command= | grep -F "/${LAUNCHER_NAME}.app/Contents/MacOS/" | grep -vF grep | awk '{print $1}')" || true
  [[ -n "${pids}" ]] || return 0
  kill ${pids} 2>/dev/null || true
  for _ in $(seq 1 20); do
    kill -0 ${pids} 2>/dev/null || return 0
    sleep 0.5
  done
  kill -9 ${pids} 2>/dev/null || true
}

status() {
  echo "==> launcher.toml hand-over flags:"
  grep -h handover_ "${DATA}/launcher.toml" 2>/dev/null || echo "(not set)"
  echo "==> handover folder:"
  ls -la "${DATA}/handover" 2>/dev/null || echo "(none)"
  if [[ -f "${DATA}/handover/handover.json" ]]; then
    echo "==> export:"
    cat "${DATA}/handover/handover.json"
  fi
  if [[ -f "${DATA}/handover/result.json" ]]; then
    echo "==> result:"
    cat "${DATA}/handover/result.json"
  fi
  echo "==> stand-in app log:"
  cat "${DATA}/handover-stub.log" 2>/dev/null || echo "(none)"
  echo "==> installed stand-in:"
  for folder in /Applications "${HOME}/Applications"; do
    if is_stub "${folder}/${STUB_NAME}"; then echo "${folder}/${STUB_NAME}"; fi
  done
  echo "==> test launcher in the work folder:"
  ls -d "${WORK}/${LAUNCHER_NAME}.app" 2>/dev/null || echo "(gone)"
  echo "==> test launcher in the Trash:"
  ls -d "${HOME}/.Trash/${LAUNCHER_NAME}"*.app 2>/dev/null || echo "(none)"
}

clean() {
  quit_launcher
  for folder in /Applications "${HOME}/Applications"; do
    if is_stub "${folder}/${STUB_NAME}"; then
      rm -rf "${folder:?}/${STUB_NAME}"
      echo "Removed ${folder}/${STUB_NAME}"
    fi
  done
  for trashed in "${HOME}/.Trash/${LAUNCHER_NAME}"*.app; do
    [[ -d "${trashed}" ]] || continue
    if [[ "$(plutil -extract CFBundleIdentifier raw -o - "${trashed}/Contents/Info.plist" 2>/dev/null)" == "${IDENTIFIER}" ]]; then
      rm -rf "${trashed}"
      echo "Removed ${trashed}"
    fi
  done
  rm -rf "${DATA}" "${WORK}"
  echo "Removed ${DATA} and ${WORK}"
}

case "${1:-}" in
  build) build ;;
  signal) [[ $# -le 2 ]] || usage; signal "${2:-app}" ;;
  mode) [[ $# -eq 2 ]] || usage; mode "$2" ;;
  result) [[ $# -eq 2 ]] || usage; result "$2" ;;
  open) open "${WORK}/${LAUNCHER_NAME}.app" ;;
  quit) quit_launcher ;;
  status) status ;;
  clean) clean ;;
  *) usage ;;
esac
