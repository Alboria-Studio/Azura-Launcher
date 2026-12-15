#!/usr/bin/env bash
# Builds a stand-in "Alboria App (DEV).app" for the hand-over's local end-to-end test
# (scripts/dev/handover-e2e.sh). It is never shipped: nothing in a player build refers to it.
#
# The stand-in has the development app's bundle id (org.alboria.app.dev) and a shell script as its
# executable. Started as the launcher starts the real app (open -a <app> --args
# --import-from-azura <export>), it checks the export, logs what it received and writes the
# result file next to the export the way the contract describes (step "app", status done), then
# quits.
# A file named handover-stub-mode in the launcher's data folder (the export's parent's parent)
# changes the outcome: failed, cancelled or silent (writes nothing, so the launcher times out).
#
# The bundle is signed ad hoc, which only the development launcher's local test accepts.
#
# Usage: scripts/dev/handover-stub-app.sh <output folder> [version]

set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 ]]; then
  echo "Usage: scripts/dev/handover-stub-app.sh <output folder> [version]" >&2
  exit 2
fi
readonly OUT="$1"
readonly VERSION="${2:-1.0.0}"
readonly APP="${OUT}/Alboria App (DEV).app"

rm -rf "${APP}"
mkdir -p "${APP}/Contents/MacOS"

cat > "${APP}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>org.alboria.app.dev</string>
  <key>CFBundleName</key><string>Alboria App (DEV)</string>
  <key>CFBundleExecutable</key><string>alboria-stub</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST

cat > "${APP}/Contents/MacOS/alboria-stub" <<'STUB'
#!/bin/bash
# The stand-in Alboria app's executable (see scripts/dev/handover-stub-app.sh).
set -u

export_path=""
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "--import-from-azura" && $# -ge 2 ]]; then
    export_path="$2"
    shift
  fi
  shift
done
[[ -n "${export_path}" ]] || exit 0

handover_dir="$(dirname "${export_path}")"
data_dir="$(dirname "${handover_dir}")"
log="${data_dir}/handover-stub.log"
result="${handover_dir}/result.json"
say() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) $*" >> "${log}"; }

now() { date -u +%Y-%m-%dT%H:%M:%SZ; }

# Writes result.json whole: a temporary file renamed into place.
write_result() {
  local step="$1" status="$2" extra="${3:-}"
  printf '{"format":1,"step":"%s","status":"%s","updated_at":"%s","app_version":"stub"%s}\n' \
    "${step}" "${status}" "$(now)" "${extra}" > "${result}.tmp"
  mv -f "${result}.tmp" "${result}"
  say "wrote ${status} for ${step}${extra}"
}

say "started with ${export_path}"
mode_bits="$(stat -f %Lp "${export_path}" 2>/dev/null || echo missing)"
say "export mode ${mode_bits}"
if ! plutil -lint -s "${export_path}" >/dev/null 2>&1 && ! /usr/bin/python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "${export_path}" 2>/dev/null; then
  say "the export is not valid JSON"
fi
step="$(plutil -extract step raw -o - "${export_path}" 2>/dev/null || echo unknown)"
format="$(plutil -extract format raw -o - "${export_path}" 2>/dev/null || echo unknown)"
game_folder="$(plutil -extract game.game_folder raw -o - "${export_path}" 2>/dev/null || echo none)"
say "export format ${format}, step ${step}, game folder ${game_folder}"
# The export must never carry a secret.
if grep -qiE 'token|password|session_key' "${export_path}"; then
  say "the export names a secret"
fi

mode="done"
[[ -f "${data_dir}/handover-stub-mode" ]] && mode="$(tr -d '[:space:]' < "${data_dir}/handover-stub-mode")"
say "mode ${mode}"

case "${mode}" in
  silent) exit 0 ;;
  failed) write_result "${step}" failed ',"error":{"code":"import_failed","message":"the stand-in app was told to fail"}'; exit 0 ;;
  cancelled) write_result "${step}" cancelled; exit 0 ;;
esac

write_result "${step}" done ',"signed_in":true'
STUB
chmod 755 "${APP}/Contents/MacOS/alboria-stub"

codesign --force --deep --sign - "${APP}"
codesign --verify --deep --strict "${APP}"
echo "${APP}"
