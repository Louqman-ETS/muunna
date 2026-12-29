#!/bin/bash
# Builds dist/Muunna.app and dist/Muunna-<version>-macos.dmg, for Apple and Intel processors.
#   SIGN="Developer ID Application: …"  signs for distribution; without it the app is signed "ad hoc",
#   which is enough on the Mac that built it.
#   TARGETS="aarch64-apple-darwin"      builds for one processor only.
#   build.sh compile | pack             does only the first or the second half.
set -euo pipefail
cd "$(dirname "$0")/../.."
here=packaging/macos
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
targets=${TARGETS:-aarch64-apple-darwin x86_64-apple-darwin}
export MACOSX_DEPLOYMENT_TARGET=11.0

if [ "${1:-compile}" = compile ]; then
  for t in $targets; do
    rustup target add "$t"
    cargo build --release --locked --target "$t" -p muunna-app -p muunna-finder
  done
fi
if [ "${1:-pack}" != pack ]; then exit; fi
join() { # name, destination
  local list=()
  for t in $targets; do list+=("target/$t/release/$1"); done
  lipo -create "${list[@]}" -output "$2"
  chmod 755 "$2"
}

app=dist/Muunna.app
ext=$app/Contents/PlugIns/MuunnaFinder.appex
rm -rf dist
mkdir -p $app/Contents/{MacOS,Resources} $ext/Contents/MacOS
join muunna-app $app/Contents/MacOS/Muunna
join muunna-finder $ext/Contents/MacOS/MuunnaFinder
sed "s/VERSION/$version/" $here/Info.plist > $app/Contents/Info.plist
sed "s/VERSION/$version/" $here/Finder.plist > $ext/Contents/Info.plist
cp packaging/icon/Muunna.icns $app/Contents/Resources/
cp -R $here/fr.lproj $here/en.lproj $app/Contents/Resources/
cp LICENSE THIRD-PARTY-NOTICES.txt $app/Contents/Resources/
plutil -lint $app/Contents/Info.plist $ext/Contents/Info.plist

options=(--force --sign "${SIGN:--}")
if [ -n "${SIGN:-}" ]; then options+=(--options runtime --timestamp); fi
codesign "${options[@]}" --entitlements $here/Finder.entitlements $ext
codesign "${options[@]}" $app
codesign --verify --strict --deep $app

stage=$(mktemp -d)
cp -R $app "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname Muunna -srcfolder "$stage" -format ULFO "dist/Muunna-$version-macos.dmg"
rm -rf "$stage"
ls -la dist
