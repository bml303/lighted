#!/bin/sh
# Install a language pack for lighted from a Zed language extension, one
# that lighted does not offer itself (Get Language Pack… in its palette,
# which needs none of the tools this does):
#   scripts/language-pack.sh EXTENSION...
# EXTENSION is the extension's name at https://github.com/zed-extensions
# (java, csharp, zig, svelte …), the URL of its git repository, or a
# folder that holds one. The same again updates a pack.
#
# What it does: it fetches the extension, builds the grammars it names, at
# the commits it names, to WASM, and puts those and the extension's
# languages/ into lighted's config folder, in languages/NAME. Nothing of
# the extension's own code is run or installed.
#
# It needs git and tree-sitter's command-line tool (`tree-sitter`, else it
# is run through npx). That tool downloads a C compiler for WASM when it
# is first used (about 300 MB, 1 GB unpacked, in the user's cache folder).
set -eu

tree_sitter_version=0.27.3 # (for npx)

say() { printf '%s\n' "$*"; }
fail() {
    printf 'language-pack.sh: %s\n' "$*" >&2
    exit 1
}

# A name that becomes part of a path, and nothing but a name.
is_name() {
    case $1 in
        '' | .* | -* | *[!A-Za-z0-9._-]*) return 1 ;;
    esac
}

# The grammars in extension.toml, one a line: name|repository|commit|path.
grammars() {
    awk '
        function put() { if (name != "") print name "|" repo "|" commit "|" path }
        /^[ \t]*\[/ {
            put(); name = repo = commit = path = ""
            if (match($0, /^[ \t]*\[[ \t]*grammars\./)) {
                name = substr($0, RLENGTH + 1)
                sub(/\].*/, "", name); gsub(/[ \t"]/, "", name)
            }
            next
        }
        name != "" && /^[ \t]*[a-z_]+[ \t]*=[ \t]*"/ {
            key = $0; sub(/[ \t]*=.*/, "", key); gsub(/[ \t]/, "", key)
            value = $0; sub(/^[^"]*"/, "", value); sub(/".*/, "", value)
            if (key == "repository") repo = value
            if (key == "commit" || key == "rev") commit = value
            if (key == "path") path = value
        }
        END { put() }
    ' "$1"
}

# The value of KEY (a string) at the top of a TOML file.
top_value() {
    awk -v key="$2" '
        /^[ \t]*\[/ { exit }
        $0 ~ "^[ \t]*" key "[ \t]*=[ \t]*\"" {
            sub(/^[^"]*"/, ""); sub(/".*/, ""); print; exit
        }
    ' "$1" | tr -d '\r'
}

# Fetch commit $2 of repository $1 into folder $3, without its history.
fetch() {
    git init -q "$3" &&
        git -C "$3" fetch -q --depth 1 -- "$1" "$2" &&
        git -C "$3" -c advice.detachedHead=false checkout -q FETCH_HEAD
}

build() {
    if command -v tree-sitter > /dev/null 2>&1; then
        tree-sitter build --wasm -o "$2" "$1"
    else
        npx --yes "tree-sitter-cli@$tree_sitter_version" build --wasm -o "$2" "$1"
    fi
}

install_pack() {
    extension=$1
    rm -rf "$work/pack" "$work/extension" "$work/grammars"
    mkdir -p "$work/pack/grammars" "$work/pack/languages" "$work/grammars"

    if [ -f "$extension/extension.toml" ]; then
        source=$(cd "$extension" && pwd)
        say "$source"
    else
        case $extension in
            *://* | *@*:*) url=$extension ;;
            *)
                is_name "$extension" || fail "'$extension' is neither an extension's name, a URL nor a folder with an extension.toml"
                url=https://github.com/zed-extensions/$extension
                ;;
        esac
        say "$url"
        source=$work/extension
        git clone -q --depth 1 -- "$url" "$source" ||
            fail "could not fetch $url"
        [ -f "$source/extension.toml" ] || fail "$url is no Zed extension: it has no extension.toml"
    fi
    [ -d "$source/languages" ] || fail "$extension has no languages (it may be a theme, or only a language server)"
    id=$(top_value "$source/extension.toml" id)
    is_name "$id" || fail "$extension has no usable id in its extension.toml"
    pack=$packs/$id
    if [ -e "$pack" ] && [ ! -f "$pack/extension.toml" ]; then
        fail "$pack is there already and was not made by this script: move it away first"
    fi

    # The grammars. One that cannot be built costs its languages only, but
    # a pack that is there already is not replaced by one with less in it.
    grammars "$source/extension.toml" | tr -d '\r' > "$work/list"
    while IFS='|' read -r name repository commit path <&3; do
        is_name "$name" || fail "'$name' is no grammar's name"
        case /$path/ in
            */../*) fail "the path of the grammar $name leaves its repository" ;;
        esac
        say "  grammar $name: building"
        if ! { fetch "$repository" "$commit" "$work/grammars/$name" &&
            build "$work/grammars/$name/$path" "$work/pack/grammars/$name.wasm"; } > "$work/log" 2>&1 < /dev/null; then
            rm -f "$work/pack/grammars/$name.wasm"
            say "  grammar $name: could not be built:"
            tail -n 5 "$work/log" | sed 's/^/    /'
            [ ! -e "$pack" ] || fail "$pack stays as it was"
        fi
        # (Its licence goes with it.)
        for file in "$work/grammars/$name"/LICENSE* "$work/grammars/$name"/LICENCE* "$work/grammars/$name"/COPYING*; do
            [ -f "$file" ] && [ -f "$work/pack/grammars/$name.wasm" ] || continue
            cp "$file" "$work/pack/grammars/$name.LICENSE"
            break
        done
        rm -rf "$work/grammars/$name"
    done 3< "$work/list"

    # The languages whose grammar is there.
    installed=
    for folder in "$source"/languages/*/; do
        language=$(basename "$folder")
        [ -f "$folder/config.toml" ] || continue
        grammar=$(top_value "$folder/config.toml" grammar)
        if [ -n "$grammar" ] && [ -f "$work/pack/grammars/$grammar.wasm" ]; then
            mkdir "$work/pack/languages/$language"
            for file in "$folder"config.toml "$folder"*.scm; do
                [ ! -f "$file" ] || cp "$file" "$work/pack/languages/$language/"
            done
            installed="$installed $language"
        else
            say "  $language: left out, its grammar (${grammar:-none named}) is not there"
        fi
    done
    [ -n "$installed" ] || fail "nothing of $extension could be installed"
    cp "$source/extension.toml" "$work/pack/"
    for file in "$source"/LICENSE* "$source"/LICENCE* "$source"/COPYING*; do
        [ ! -f "$file" ] || cp "$file" "$work/pack/"
    done

    # Whole or not at all: copied beside the old one, then in its place.
    mkdir -p "$packs"
    new=$config/lighted/.language-pack-$id
    rm -rf "$new"
    cp -R "$work/pack" "$new"
    rm -rf "$pack"
    mv "$new" "$pack"
    say "  installed in $pack:$installed"
}

case ${1:-} in
    '' | -h | --help)
        sed -n '2,/^set -eu/{/^#/!d;s/^# \{0,1\}//;p;}' "$0"
        [ $# -gt 0 ] && exit 0
        exit 2
        ;;
esac

command -v git > /dev/null 2>&1 || fail "git is needed"
command -v tree-sitter > /dev/null 2>&1 || command -v npx > /dev/null 2>&1 ||
    fail "tree-sitter's command-line tool is needed: npm install -g tree-sitter-cli, or cargo install tree-sitter-cli"

# lighted's config folder, as lighted finds it.
if [ -n "${XDG_CONFIG_HOME:-}" ]; then
    config=$XDG_CONFIG_HOME
else
    case $(uname -s) in
        MINGW* | MSYS* | CYGWIN*) config=$(cygpath -u "$APPDATA") ;;
        *) config=$HOME/.config ;;
    esac
fi
packs=$config/lighted/languages

# (A repository that is not there is an error, not a question.)
export GIT_TERMINAL_PROMPT=0

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

for extension in "$@"; do
    install_pack "$extension"
done
say "lighted reads the packs when it starts."
