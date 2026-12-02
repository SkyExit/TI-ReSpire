#!/usr/bin/env bash
set -euo pipefail

arm64=$1
x86=$2
out=$3
repository=$(cd "$(dirname "$0")/../.." && pwd)
version=$(awk -F '"' '/^version = "/ {print $2; exit}' "$repository/Cargo.toml")

mkdir -p "$out"
work=$(mktemp -d "$out/.respire-macos.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
bundle="$work/TI-ReSpire.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m644 "$repository/packaging/macos/Info.plist" "$bundle/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$bundle/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$bundle/Contents/Info.plist"
for executable in ti-respire ti-respire-cli; do
    lipo -create "$arm64/$executable" "$x86/$executable" -output "$bundle/Contents/MacOS/$executable"
    chmod 0755 "$bundle/Contents/MacOS/$executable"
    lipo -verify_arch arm64 x86_64 "$bundle/Contents/MacOS/$executable"
done
cp "$repository/LICENSE" "$repository/NOTICE.md" "$bundle/Contents/Resources/"
codesign --force --deep --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
ln -s /Applications "$work/Applications"
hdiutil create -ov -format UDZO -fs HFS+ -volname TI-ReSpire -srcfolder "$work" "$out/TI-ReSpire-$version-macos-universal.dmg"
