#!/bin/sh
# Build the language packs lighted offers to download (Get Language
# Pack…), those in scripts/language-packs.txt:
#   scripts/build-language-packs.sh OUT
# OUT gets an archive of each, and index.json, which lists them: what
# .github/workflows/language-packs.yml publishes, and lighted reads
# (src/pack_source.rs).
#
# It needs what scripts/language-pack.sh does: git and tree-sitter's
# command-line tool. Those who download the packs need neither.
set -eu

[ $# -eq 1 ] || {
    sed -n '2,/^set -eu/{/^#/!d;s/^# \{0,1\}//;p;}' "$0"
    exit 2
}
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

fail() {
    printf 'build-language-packs.sh: %s\n' "$*" >&2
    exit 1
}
sha256() {
    if command -v sha256sum > /dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1
}

export COPYFILE_DISABLE=1 # (A Mac's tar adds files of its own.)
separator=
printf '{"format": 1, "packs": [' > "$work/index.json"
grep -v '^[[:space:]]*\(#\|$\)' "$here/language-packs.txt" > "$work/list"
while read -r extension commit brings <&3; do
    source=$work/$extension
    git init -q "$source"
    git -C "$source" fetch -q --depth 1 -- "https://github.com/zed-extensions/$extension" "$commit"
    git -C "$source" -c advice.detachedHead=false checkout -q FETCH_HEAD
    XDG_CONFIG_HOME=$work/config sh "$here/language-pack.sh" "$source" < /dev/null | sed '$d'

    # (An extension may call itself otherwise than its repository.)
    set -- "$work"/config/lighted/languages/*/
    [ $# -eq 1 ] || fail "$extension: one pack expected"
    pack=${1%/}
    id=$(basename "$pack")
    # Where a grammar is missing, language-pack.sh only says so.
    grep -o '^\[grammars\.[^]]*' "$pack/extension.toml" | sed 's/.*\.//;s/"//g' > "$work/grammars"
    while read -r grammar; do
        [ -f "$pack/grammars/$grammar.wasm" ] || fail "$id: the grammar $grammar is missing"
        [ -f "$pack/grammars/$grammar.LICENSE" ] || fail "$id: the grammar $grammar has no licence"
    done < "$work/grammars"
    [ -f "$pack/LICENSE" ] || fail "$id has no licence"
    version=$(sed -n 's/^version *= *"\([0-9A-Za-z.+-]*\)".*/\1/p' "$pack/extension.toml" | head -n 1)

    # In the same order with the same dates: the same files make the same
    # archive, whose name says what is in it.
    (cd "$pack" && find . -type f | sed 's|^\./||' | LC_ALL=C sort) > "$work/files"
    (cd "$pack" && find . -exec touch -t 202001010000 {} + && chmod -R u=rwX,go=rX .)
    tar -C "$pack" --format ustar -cf "$work/pack.tar" -T "$work/files"
    gzip -9 -n -f "$work/pack.tar"
    sum=$(sha256 "$work/pack.tar.gz")
    file=$id-$(printf %.12s "$sum").tar.gz
    mv "$work/pack.tar.gz" "$out/$file"
    printf '%s\n  {"id": "%s", "brings": "%s", "version": "%s", "file": "%s", "sha256": "%s"}' \
        "$separator" "$id" "$brings" "$version" "$file" "$sum" >> "$work/index.json"
    separator=,
    rm -rf "$work/config" "$source"
done 3< "$work/list"
printf '\n]}\n' >> "$work/index.json"
mv "$work/index.json" "$out/index.json"
