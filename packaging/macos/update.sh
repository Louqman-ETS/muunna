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
target=$(uname -m | sed s/arm64/aarch64/)-apple-darwin
dmg=$(ls "$PWD"/dist/Muunna-*-macos.dmg)
app=/Applications/Muunna.app
folder="$HOME/Library/Application Support/Muunna/updates"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
csrutil status

MUUNNA_API=http://127.0.0.1:8127 MUUNNA_AS=0.0.1 MACOSX_DEPLOYMENT_TARGET=11.0 \
  cargo build --release --locked --target "$target" -p muunna-app --bin muunna-app || exit 1
rm -rf /tmp/old.app
ditto dist/Muunna.app /tmp/old.app
cp "target/$target/release/muunna-app" /tmp/old.app/Contents/MacOS/Muunna
plutil -replace CFBundleShortVersionString -string 0.0.1 /tmp/old.app/Contents/Info.plist
codesign --force --sign - /tmp/old.app

server=
serve() { [ -n "$server" ] && kill "$server"; python3 packaging/update-server.py 8127 "$dmg" "$@" > dist/server.txt & server=$!; sleep 2; }
old() { killall Muunna 2>/dev/null; sleep 1; rm -rf $app; ditto /tmp/old.app $app; }
now() { plutil -extract CFBundleShortVersionString raw $app/Contents/Info.plist 2>/dev/null; }
is_new() { [ "$(now)" = "$version" ]; }
running() { pgrep -x Muunna >/dev/null; }
gone() { ! running; }
again() { rm -f "$folder"/{next,off}.txt; }
ui() { osascript -e "tell application \"System Events\" to tell process \"Muunna\" to $1" 2>&1; }

old; serve; rm -rf "$folder"
echo "--- found without asking anything"
open -a $app
check "the new version is downloaded" wait_for test -f "$folder/ready.txt"
sleep 3
shot update-ready
ui 'click menu item 2 of menu 1 of menu bar item 2 of menu bar 1' > /dev/null; sleep 1.5
shot update-page
ui 'key code 36'; sleep 1
echo "--- restart into the new version"
id=io.github.louqman-ets.muunna.finder
pluginkit -m -i $id
ui 'click (first button of window 1 whose title contains "Redémarrer")'
ui 'get title of every button of window 1'
SECONDS=0
check "the new version is installed" wait_for is_new
check "and opens by itself ($SECONDS s)" wait_for running
sleep 3
shot update-after
check "signature" codesign --verify --strict --deep $app
check "no file left beside the app" bash -c '! ls -A /Applications | grep -i "\.muunna"'
xattr -r $app | head -3
pluginkit -m -v -i $id
check "the Finder extension is still allowed" bash -c "pluginkit -m -i $id | grep -q '+'"

echo "--- installed when the app is left"
old; again; rm -f "$folder/ready.txt"
open -a $app
check "downloaded again" wait_for test -f "$folder/ready.txt"
sleep 1
osascript -e 'tell application "Muunna" to quit'
check "the new version is installed" wait_for is_new
sleep 3
check "and nothing opens" gone

echo "--- from the Finder menu only"
old; again; rm -f "$folder/ready.txt"
cp samples/guide.md /tmp/guide.md; rm -f /tmp/guide.pdf
open 'muunna://convert?to=pdf&file=/tmp/guide.md'
check "the conversion is made" wait_for test -f /tmp/guide.pdf
check "then the new version is installed" wait_for is_new
sleep 2

echo "--- turned off"
old; again; rm -f "$folder/ready.txt"; touch "$folder/off.txt"
asked=$(wc -l < dist/server.txt)
$app/Contents/MacOS/Muunna --update
check "nothing is asked on the network" [ "$(wc -l < dist/server.txt)" = "$asked" ]

echo "--- a file that is not the right one"
diag() { echo "DIAG $1"; date; cat dist/server.txt | sed 's/^/  srv /'; ls -laT "$folder" | sed 's/^/  dir /'; echo "  next $(cat "$folder/next.txt" 2>/dev/null) now $(date +%s)"; ps axo pid,ppid,lstart,command | grep -iE "muunna|update-server" | grep -v "grep\|runner/work" | cut -c1-170 | sed 's/^/  ps /'; lsof "$HOME/Library/Application Support/Muunna/"*.lock 2>/dev/null | sed 's/^/  lock /'; curl -s -o /dev/null -w "  curl %{http_code}\n" --max-time 5 "http://127.0.0.1:8127/releases?per_page=20"; }
diag before
old; again; rm -f "$folder/ready.txt"
serve wrong
$app/Contents/MacOS/Muunna --update
diag after-wrong
check "is never installed" [ "$(now)" = 0.0.1 ]
tail -4 dist/server.txt
log show --last 4m --style compact --predicate 'eventMessage CONTAINS[c] "muunna" AND (eventMessage CONTAINS "kTCCServiceSystemPolicyAppBundles" OR eventMessage CONTAINS "prevented")' | tail -8 | cut -c1-300

# The version people have today: its published disk image, then the same program looking at the local server.
last=$(git ls-remote --tags --sort=-v:refname origin 'v*' | sed 's|.*/||' | grep -E '^v[0-9.]+$' | grep -vx "v$version" | head -1)
echo "--- from the last release, $last"
curl -fsSL -o /tmp/last.dmg "https://github.com/Louqman-ETS/muunna/releases/download/$last/Muunna-${last#v}-macos.dmg"
hdiutil attach -quiet -nobrowse -mountpoint /tmp/last /tmp/last.dmg
rm -rf /tmp/old.app; ditto /tmp/last/Muunna.app /tmp/old.app; hdiutil detach -quiet /tmp/last
git fetch --quiet --depth 1 origin tag "$last" && git worktree add --quiet dist/last "$last"
MUUNNA_API=http://127.0.0.1:8127 MACOSX_DEPLOYMENT_TARGET=11.0 \
  cargo build --release --locked --manifest-path dist/last/Cargo.toml --target-dir target --target "$target" -p muunna-app --bin muunna-app
check "it can be built" [ $? = 0 ]
cp "target/$target/release/muunna-app" /tmp/old.app/Contents/MacOS/Muunna
codesign --force --sign - /tmp/old.app
old; again; rm -f "$folder/ready.txt"; serve
check "the published $last is installed" [ "v$(now)" = "$last" ]
diag before-last
open -a $app
sleep 8; diag during
check "the new version is downloaded" wait_for test -f "$folder/ready.txt"
diag after-last
sleep 1
osascript -e 'tell application "Muunna" to quit'
check "$last becomes $version when it is left" wait_for is_new
sleep 2
rm -f /tmp/last.md /tmp/last.pdf; cp samples/guide.md /tmp/last.md
open 'muunna://convert?to=pdf&file=/tmp/last.md'
check "and it converts" wait_for test -f /tmp/last.pdf
kill $server
echo "$bad failed"
exit $bad
