#!/bin/sh
# Make the release archive from a finished release build:
#   scripts/package.sh [OUT_DIR]
# writes OUT_DIR/lighted-VERSION-ARCH-linux.tar.gz and its .sha256.
# The archive is laid out like an install prefix (bin/, share/), so that
# copying its contents into ~/.local or /usr/local installs the app.
set -eu

cd "$(dirname "$0")/.."
out=${1:-target/dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name=lighted-$version-$(uname -m)-linux
id=io.github.bml303.lighted
stage=$out/$name

rm -rf "$stage"
install -Dm755 target/release/lighted "$stage/bin/lighted"
install -Dm644 assets/desktop/$id.desktop -t "$stage/share/applications"
install -Dm644 assets/desktop/$id.svg -t "$stage/share/icons/hicolor/scalable/apps"
install -Dm644 assets/desktop/$id.metainfo.xml -t "$stage/share/metainfo"
install -Dm644 LICENSE "$stage/share/licenses/lighted/LICENSE"
install -Dm644 assets/fonts/LICENSE-FiraCode.txt assets/fonts/LICENSE-SymbolsNerdFont.txt -t "$stage/share/licenses/lighted"
install -Dm644 README.md CHANGELOG.md -t "$stage/share/doc/lighted"
install -Dm644 docs/GUIDE.md -t "$stage/share/doc/lighted/docs"
install -Dm755 scripts/language-pack.sh -t "$stage/share/lighted"

# (The same bytes whoever packs it, and whenever.)
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 \
    -C "$out" -czf "$out/$name.tar.gz" "$name"
rm -rf "$stage"
(cd "$out" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "$out/$name.tar.gz"
