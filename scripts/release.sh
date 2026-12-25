#!/bin/sh
# Builds target/AucepsDisk-<version>-arm64.dmg for a GitHub release.
# A development certificate holds its owner's email, and the compiler records the
# home folder, so a release uses neither.
set -e
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export RUSTFLAGS="--remap-path-prefix=$PWD=auceps-disk --remap-path-prefix=$HOME=home"
export MACOSX_DEPLOYMENT_TARGET=14.0
APPLE_SIGNING_IDENTITY=- bun tauri build

app=target/release/bundle/macos/AucepsDisk.app
codesign --verify --deep --strict "$app"
if grep -rqa "$HOME" "$app" || codesign -dvv "$app" 2>&1 | grep -q Authority; then
  echo "The app still holds personal data" >&2
  exit 1
fi

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
cp -R "$app" "$folder/"
ln -s /Applications "$folder/Applications"
dmg="target/AucepsDisk-$version-arm64.dmg"
hdiutil create -quiet -ov -volname AucepsDisk -srcfolder "$folder" -format UDZO "$dmg"
echo "$dmg"
