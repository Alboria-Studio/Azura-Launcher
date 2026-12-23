#!/usr/bin/env bash
# Checks that a repository's workflows and actions run only third-party code that cannot change
# under them. A tag or a branch of an action moves whenever its owner (or whoever takes over their
# account) moves it, and the next run then executes the new code with the job's secrets; a commit
# and an image digest never change.
#
# In .github/workflows/*.yml, .github/actions/**/action.yml and action.yml at the root:
#   - every `uses:` names a full commit (owner/repo[/path]@<40 hex digits>), or an image by digest
#     (docker://image@sha256:<64 hex digits>); a path of this same repository (./...) is allowed;
#   - every container image (`image:`, `container:` or an input whose name ends in _image) is given
#     by digest, unless it is an expression: the caller that gives the value is checked instead;
#   - each of them says on its line which version that is, in a comment a person can read: a version
#     (# v7.0.1), a date for an action without releases (# master 2026-12-10), any name for an image
#     (# jammy-2). A bare major (# v7) says nothing, since that tag moves;
#   - a workflow of Alboria-Studio/release-tools gets `tools_ref` with the commit of its `uses:`, so
#     its scripts are the ones of that same commit.
#
# It reads lines, not YAML: a `uses:` written in a form it cannot read counts as not pinned.
#
# The same file is kept in Alboria-Studio/release-tools and in Alboria-Studio/Azura-Launcher
# (scripts/); change both together. Written for bash 3.2 and for the awk of macOS and of Ubuntu
# (mawk, without {n} in patterns).
#
# Usage: scripts/check-action-pins.sh [<repository folder>]   (default: this repository)

set -euo pipefail

readonly ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"

FILES=()
for file in "${ROOT}"/action.yml "${ROOT}"/action.yaml "${ROOT}"/.github/workflows/*.yml "${ROOT}"/.github/workflows/*.yaml; do
  [[ ! -f "${file}" ]] || FILES+=("${file}")
done
if [[ -d "${ROOT}/.github/actions" ]]; then
  while IFS= read -r file; do
    FILES+=("${file}")
  done < <(find "${ROOT}/.github/actions" -type f \( -name action.yml -o -name action.yaml \))
fi
# Nothing to read means the wrong folder, not a repository in order.
if ((${#FILES[@]} == 0)); then
  echo "No workflows in ${ROOT}." >&2
  exit 1
fi

# shellcheck disable=SC2016 # awk, not shell: its $0 is the line
awk -v root="${ROOT}/" '
  function report(line, what) {
    report_in(FILENAME, line, what)
  }
  function report_in(file, line, what) {
    if (index(file, root) == 1) file = substr(file, length(root) + 1)
    print file ":" line ": " what
    bad++
  }
  function is_hex(text, digits) {
    return length(text) == digits && text !~ /[^0-9a-f]/
  }
  # Whether an image is given by digest.
  function has_digest(image,   at) {
    at = index(image, "@sha256:")
    return at > 1 && is_hex(substr(image, at + 8), 64)
  }
  # Splits what follows a key into value (without its quotes) and comment.
  function read_value(text,   quote, end) {
    comment = ""
    sub(/^[ \t]+/, "", text)
    quote = substr(text, 1, 1)
    if (quote == "\"" || quote == "\047") {
      end = index(substr(text, 2), quote)
      value = end ? substr(text, 2, end - 1) : text
      text = end ? substr(text, end + 2) : ""
    } else if (quote == "#") {
      value = ""
    } else {
      end = match(text, /[ \t]#/)
      value = end ? substr(text, 1, end - 1) : text
      text = end ? substr(text, end) : ""
      sub(/[ \t,}]+$/, "", value)
    }
    if (match(text, /#/)) {
      comment = substr(text, RSTART + 1)
      gsub(/^[ \t]+|[ \t]+$/, "", comment)
    }
  }
  # Puts what follows the key (a pattern) in rest; false when the line does not have that key.
  function has_key(line, key) {
    if (!match(line, "(^|[ \t{,-])[\"\047]?" key "[\"\047]?[ \t]*:([ \t]|$)")) return 0
    rest = substr(line, RSTART + RLENGTH)
    return 1
  }
  function end_call() {
    if (call != "") report_in(call_file, call_line, "release-tools is called without tools_ref: give it " call)
    call = ""
  }
  # A call is over at the next `uses:`, at the end of its file and at the end of the last one.
  FNR == 1 { end_call() }
  { sub(/\r$/, "") }
  /^[ \t]*#/ { next }

  has_key($0, "uses") {
    end_call()
    read_value(rest)
    if (value ~ /^\.\//) next
    if (value ~ /^docker:\/\//) {
      if (!has_digest(value)) report(FNR, "image not given by digest: " value)
      else if (comment == "") report(FNR, "no version in a comment: " value)
      next
    }
    at = index(value, "@")
    ref = at ? substr(value, at + 1) : ""
    if (!is_hex(ref, 40)) report(FNR, "not pinned to a full commit: " value)
    else if (comment !~ /[0-9]+\.[0-9]+/ && comment !~ /[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]/)
      report(FNR, "no exact version (or date) in a comment: " value)
    if (tolower(value) ~ /^alboria-studio\/release-tools\//) {
      call = ref == "" ? "a commit" : ref
      call_file = FILENAME
      call_line = FNR
    }
    next
  }

  call != "" && has_key($0, "tools_ref") {
    read_value(rest)
    if (value != call) report(FNR, "tools_ref is not the commit of its uses: (" call "): " value)
    call = ""
    next
  }

  has_key($0, "([a-z_]*_)?image") || has_key($0, "container") {
    read_value(rest)
    # Nothing: a mapping follows, or an input is declared. An expression: checked where it is given.
    if (value == "" || value ~ /^\$\{\{/ || value ~ /^\{/) next
    if (!has_digest(value)) report(FNR, "image not given by digest: " value)
    else if (comment == "") report(FNR, "no version in a comment: " value)
  }

  END {
    end_call()
    if (bad) exit 1
  }
' "${FILES[@]}" >&2 || {
  echo "Pin what is listed above to a full commit or digest (README, Updating the pinned actions)." >&2
  exit 1
}
echo "Every action and image of ${#FILES[@]} files is pinned."
