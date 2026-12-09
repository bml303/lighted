#!/bin/sh
# Print the part of CHANGELOG.md that is about one version:
#   scripts/release-notes.sh 0.2.2
# Fails if there is none.
set -eu

cd "$(dirname "$0")/.."
notes=$(awk -v want="## $1" '
    index($0, "## ") == 1 { on = ($0 == want || index($0, want " ") == 1); next }
    on { print }
' CHANGELOG.md)
[ -n "$(printf %s "$notes" | tr -d '[:space:]')" ] || {
    echo "CHANGELOG.md says nothing about $1" >&2
    exit 1
}
printf '%s\n' "$notes" | sed -e '/./,$!d'
