#!/bin/bash
# Tries real updates: an app that believes it is 0.0.1 finds the disk image of dist on a local server.
# Meant for a throwaway machine, after smoke.sh.
set -u
cd "$(dirname "$0")/../.."
bad=0
check() { # name, command…
  local name=$1; shift
  if "$@"; then echo "PASS  $name"; else echo "FAIL  $name"; bad=$((bad + 1)); fi
}
wait_for() { for _ in $(seq 150); do "$@" && return 0; sleep 0.2; done; return 1; }
shot() {
  screencapture -x "dist/shots/$1.png" || return
  if [ -n "${SHOTS_IN_LOG:-}" ]; then
    sips -Z 1400 -s format jpeg -s formatOptions 60 "dist/shots/$1.png" --out /tmp/shot.jpg >/dev/null
    echo "SHOT $1 $(base64 -i /tmp/shot.jpg | tr -d '\n')"
  fi
}
key=github_pat_11111111111111111111
target=$(uname -m | sed s/arm64/aarch64/)-apple-darwin
dmg=$(ls "$PWD"/dist/Kimia-*-macos.dmg)
app=/Applications/Kimia.app
folder="$HOME/Library/Application Support/Kimia/updates"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
csrutil status

KIMIA_API=http://127.0.0.1:8127 KIMIA_AS=0.0.1 MACOSX_DEPLOYMENT_TARGET=11.0 \
  cargo build --release --locked --target "$target" -p kimia-app --bin kimia-app || exit 1
rm -rf /tmp/old.app
ditto dist/Kimia.app /tmp/old.app
cp "target/$target/release/kimia-app" /tmp/old.app/Contents/MacOS/Kimia
plutil -replace CFBundleShortVersionString -string 0.0.1 /tmp/old.app/Contents/Info.plist
codesign --force --sign - /tmp/old.app

server=
serve() { [ -n "$server" ] && kill "$server"; python3 packaging/update-server.py 8127 $key "$dmg" "$@" > dist/server.txt & server=$!; sleep 2; }
old() { killall Kimia 2>/dev/null; sleep 1; rm -rf $app; ditto /tmp/old.app $app; }
now() { plutil -extract CFBundleShortVersionString raw $app/Contents/Info.plist 2>/dev/null; }
is_new() { [ "$(now)" = "$version" ]; }
running() { pgrep -x Kimia >/dev/null; }
gone() { ! running; }
again() { rm -f "$folder"/{next,refused}.txt; }
ui() { osascript -e "tell application \"System Events\" to tell process \"Kimia\" to $1" 2>&1; }

old; serve
echo "--- the user gives the key"
open -a $app; sleep 3
give() {
  ui 'click menu item 2 of menu 1 of menu bar item 2 of menu bar 1' > /dev/null; sleep 1.5
  printf %s "$1" | pbcopy
  ui 'keystroke "v" using command down'; sleep 0.5
  shot "$2"
  ui 'key code 36'; sleep 3
}
give github_pat_00000000000000000000 update-key
shot update-wrong
check "a wrong key turns nothing on" [ ! -e "$folder/on.txt" ]
ui 'key code 53'; sleep 1
give $key update-key-2
check "the new version is downloaded" wait_for test -f "$folder/ready.txt"
sleep 2
shot update-ready
check "the key is in no file" bash -c "! grep -rqs $key '$HOME/Library/Application Support/Kimia' --include='*.txt' --include='*.json'"
ui 'key code 53'; ui 'key code 36'; sleep 1
echo "--- restart into the new version"
id=io.github.louqman-ets.kimia.finder
pluginkit -m -i $id
ui 'click (first button of window 1 whose title contains "Redémarrer")'
ui 'get title of every button of window 1'
SECONDS=0
check "the new version is installed" wait_for is_new
check "and opens by itself ($SECONDS s)" wait_for running
sleep 3
shot update-after
check "signature" codesign --verify --strict --deep $app
check "no file left beside the app" bash -c '! ls -A /Applications | grep -i "\.kimia"'
xattr -r $app | head -3
pluginkit -m -v -i $id
check "the Finder extension is still allowed" bash -c "pluginkit -m -i $id | grep -q '+'"
check "without any question of the Keychain" bash -c '! pgrep -x SecurityAgent'

echo "--- installed when the app is left"
old; again; rm -f "$folder/ready.txt"
open -a $app
check "downloaded again" wait_for test -f "$folder/ready.txt"
sleep 1
osascript -e 'tell application "Kimia" to quit'
check "the new version is installed" wait_for is_new
sleep 3
check "and nothing opens" gone

echo "--- from the Finder menu only"
old; again; rm -f "$folder/ready.txt"
cp samples/guide.md /tmp/guide.md; rm -f /tmp/guide.pdf
open 'kimia://convert?to=pdf&file=/tmp/guide.md'
check "the conversion is made" wait_for test -f /tmp/guide.pdf
check "then the new version is installed" wait_for is_new
sleep 2

echo "--- a file that is not the right one"
old; again; rm -f "$folder/ready.txt"
serve wrong
$app/Contents/MacOS/Kimia --update
check "is never installed" [ "$(now)" = 0.0.1 ]
tail -4 dist/server.txt
log show --last 4m --style compact --predicate 'eventMessage CONTAINS[c] "kimia" AND (eventMessage CONTAINS "kTCCServiceSystemPolicyAppBundles" OR eventMessage CONTAINS "prevented")' | tail -8 | cut -c1-300
kill $server
security delete-generic-password -s Kimia >/dev/null 2>&1
echo "$bad failed"
exit $bad
