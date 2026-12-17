#!/bin/sh
# Make the Mac's release archive from a finished release build:
#   scripts/package-macos.sh [OUT_DIR]
# writes OUT_DIR/lighted-VERSION-arm64-macos.zip (lighted.app inside) and
# its .sha256.
#
# Signing, when these are set (as the release workflow does when it has
# the Apple secrets):
#   MACOS_SIGN_IDENTITY  a "Developer ID Application: …" identity in the
#                        keychain: the app is signed with it, with the
#                        hardened runtime that notarization asks for.
#   NOTARY_APPLE_ID, NOTARY_TEAM_ID, NOTARY_PASSWORD
#                        an Apple ID, its team and an app-specific
#                        password: the app is notarized and the ticket
#                        stapled to it, so it opens without a warning.
#   NOTARY_PROFILE       instead of those three, on your own Mac: a profile
#                        stored with `xcrun notarytool store-credentials`,
#                        so the password stays in the keychain.
# Without them the app is signed ad hoc: it runs, but a downloaded copy
# has to be let through Gatekeeper once (see docs/GUIDE.md, Installing).
set -eu

cd "$(dirname "$0")/.."
out=${1:-target/dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name=lighted-$version-$(uname -m)-macos
stage=$out/$name
app=$stage/lighted.app

rm -rf "$stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
sed "s/@VERSION@/$version/g" assets/macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" > /dev/null
printf 'APPL????' > "$app/Contents/PkgInfo"
install -m755 target/release/lighted "$app/Contents/MacOS/lighted"
install -m644 assets/macos/lighted.icns "$app/Contents/Resources/lighted.icns"
install -m644 LICENSE assets/fonts/LICENSE-FiraCode.txt assets/fonts/LICENSE-SymbolsNerdFont.txt README.md CHANGELOG.md \
    "$app/Contents/Resources/"
mkdir -p "$app/Contents/Resources/docs"
install -m644 docs/GUIDE.md "$app/Contents/Resources/docs/"
mkdir -p "$app/Contents/Resources/scripts"
install -m755 scripts/language-pack.sh "$app/Contents/Resources/scripts/"

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    # (With what the hardened runtime has to allow: see the file.)
    codesign --force --options runtime --timestamp \
        --entitlements assets/macos/lighted.entitlements \
        --sign "$MACOS_SIGN_IDENTITY" "$app"
else
    codesign --force --sign - "$app"
fi
codesign --verify --strict --verbose=2 "$app"

if [ -n "${NOTARY_PROFILE:-}" ]; then
    set -- --keychain-profile "$NOTARY_PROFILE"
elif [ -n "${NOTARY_APPLE_ID:-}" ]; then
    set -- --apple-id "$NOTARY_APPLE_ID" --team-id "$NOTARY_TEAM_ID" \
        --password "$NOTARY_PASSWORD"
else
    set --
fi
if [ $# -gt 0 ]; then
    # (Apple takes a zip of the app, and gives back a ticket for the app.)
    ditto -c -k --keepParent "$app" "$stage/notarize.zip"
    xcrun notarytool submit "$stage/notarize.zip" "$@" --wait
    rm "$stage/notarize.zip"
    xcrun stapler staple "$app"
    spctl --assess --type execute --verbose "$app"
fi

# (ditto keeps what a signed app needs that zip would lose.)
ditto -c -k --sequesterRsrc --keepParent "$app" "$out/$name.zip"
rm -rf "$stage"
(cd "$out" && shasum -a 256 "$name.zip" > "$name.zip.sha256")
echo "$out/$name.zip"
