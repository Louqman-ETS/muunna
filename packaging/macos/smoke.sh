#!/bin/bash
# Installs the app like a user would, then checks conversions, the Finder extension and the window.
# Meant for a throwaway machine. Pictures go to dist/shots.
set -u
cd "$(dirname "$0")/../.."
bad=0
check() { # name, command…
  local name=$1; shift
  if "$@"; then echo "PASS  $name"; else echo "FAIL  $name"; bad=$((bad + 1)); fi
}
wait_for() { for _ in $(seq 100); do "$@" && return 0; sleep 0.2; done; return 1; }
shot() {
  screencapture -x "dist/shots/$1.png" || { echo "no picture $1"; return; }
  if [ -n "${SHOTS_IN_LOG:-}" ]; then
    sips -Z 1400 -s format jpeg -s formatOptions 60 "dist/shots/$1.png" --out /tmp/shot.jpg >/dev/null
    echo "SHOT $1 $(base64 -i /tmp/shot.jpg | tr -d '\n')"
  fi
}
mkdir -p dist/shots
sw_vers; uname -m
if [ -n "${LANGUAGE:-}" ]; then defaults write -g AppleLanguages -array "$LANGUAGE"; fi

hdiutil attach -quiet -nobrowse -mountpoint /tmp/muunna-dmg dist/Muunna-*-macos.dmg
rm -rf /Applications/Muunna.app
ditto /tmp/muunna-dmg/Muunna.app /Applications/Muunna.app
hdiutil detach -quiet /tmp/muunna-dmg
app=/Applications/Muunna.app
check "signature" codesign --verify --strict --deep $app
lipo -archs $app/Contents/MacOS/Muunna
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f $app

dir="$HOME/Desktop/Été & essais"
mkdir -p "$dir"
cp samples/* "$dir/"

echo "--- command line"
cli=target/$(uname -m | sed s/arm64/aarch64/)-apple-darwin/release/muunna
sips -s format heic "$dir/photo.png" --out "$dir/iphone.heic" >/dev/null
for c in "iphone.heic jpg" "guide.md pdf" "guide.md docx" "rapport.docx pdf" "photo.png jpg" "photo.png webp" "draw.svg png" "data.csv xlsx" "api.json yaml"; do
  set -- $c
  out=$( { TIMEFORMAT=%3R; time "$cli" "$dir/$1" --to "$2" -o "/tmp/muunna-$2" >/dev/null; } 2>&1 ); code=$?
  check "$1 -> $2 (${out//$'\n'/ } s)" [ $code = 0 ]
done
"$cli" "$dir/guide.md" --to pdf -o "$dir/une.pdf"
check "pdf -> docx" "$cli" "$dir/une.pdf" --to docx -o "$dir/retour.docx"

echo "--- lighter files"
"$cli" "$dir/photo.png" --to jpg -q 97 -o "$dir/grande.jpg"
prints=$(cd "$dir" && shasum grande.jpg une.pdf film.mp4 photo.png rapport.docx)
"$cli" --compress "$dir"/{grande.jpg,une.pdf,film.mp4,photo.png,rapport.docx} -o /tmp/muunna-light
check "the command line makes files lighter" [ $? = 0 ]
ls -l /tmp/muunna-light "$dir" | awk '{print "      " $5, $9, $10, $11, $12}'
lighter() { local m; m=$(ls /tmp/muunna-light/"${1%.*}"* | head -1); [ -n "$m" ] && [ "$(stat -f %z "$m")" -lt "$(stat -f %z "$dir/$1")" ]; }
check "the photo is lighter" lighter grande.jpg
check "the video is lighter" lighter film.mp4
check "the originals are intact" [ "$prints" = "$(cd "$dir" && shasum grande.jpg une.pdf film.mp4 photo.png rapport.docx)" ]
open "$(python3 -c "import sys,urllib.parse as u; print('muunna://compress?file='+u.quote(sys.argv[1]))" "$dir/grande.jpg")"
beside() { ls "$dir" | grep -q "^grande - "; }
check "the Finder request makes a lighter copy beside the original" wait_for beside

echo "--- request of the Finder extension"
url=$(python3 -c "import sys,urllib.parse as u; print('muunna://convert?to=pdf&file='+u.quote(sys.argv[1]))" "$dir/guide.md")
open "$url"
check "makes the pdf next to the original" wait_for test -f "$dir/guide.pdf"
sleep 1
check "the app leaves by itself" bash -c '! pgrep -x Muunna'

echo "--- Finder extension"
id=io.github.louqman-ets.muunna.finder
pluginkit -a $app/Contents/PlugIns/MuunnaFinder.appex
pluginkit -e use -i $id
pluginkit -m -v -i $id
check "known to macOS" bash -c "pluginkit -m -i $id | grep muunna"
killall Finder; sleep 3
open -R "$dir/guide.md"
check "started by the Finder" wait_for pgrep -x MuunnaFinder
sleep 2
shot finder

echo "--- window"
open -a $app
check "window opens" wait_for pgrep -x Muunna
sleep 3
shot window-empty
open -a $app "$dir/photo.png" "$dir/guide.md" "$dir/rapport.docx"
sleep 3
shot window-files
ps -o rss= -p "$(pgrep -x Muunna)" | awk '{printf "      memory: %d MB\n", $1/1024}'
before=$(ls "$dir" | wc -l)
osascript -e 'tell application "System Events" to tell process "Muunna" to get entire contents of window 1' 2>&1 | tr ',' '\n' | grep -E "button|pop up|static" | head -30
osascript -e 'tell application "System Events" to tell process "Muunna" to key code 36'
more() { [ "$(ls "$dir" | wc -l)" -gt "$before" ]; }
check "the Convert button makes files" wait_for more
sleep 1
shot window-done
osascript -e 'tell application "Muunna" to quit' ; killall Muunna 2>/dev/null

echo "--- a video made lighter from the menu"
open "$(python3 -c "import sys,urllib.parse as u; print('muunna://compress?file='+u.quote(sys.argv[1]))" "$dir/film.mp4")"
video() { ls "$dir" | grep -q "^film - "; }
check "the lighter video is made" wait_for video
osascript -e 'tell application "Muunna" to quit'; killall Muunna 2>/dev/null; sleep 1

echo "--- several files in one"
echo premier > "$dir/un.txt"; echo second > "$dir/deux.txt"; echo dernier > "$dir/trois.txt"
open "$(python3 -c "import sys,urllib.parse as u; print('muunna://merge?'+'&'.join('file='+u.quote(f) for f in sys.argv[1:]))" "$dir"/{un,deux,trois}.txt)"
sleep 3
shot merge-files
ui() { osascript -e "tell application \"System Events\" to tell process \"Muunna\" to $1" 2>&1; }
# un.txt, the last by name, is dragged above the first one.
from=$(ui "get position of row 3 of table 1 of scroll area 1 of window 1"); to=$(ui "get position of row 1 of table 1 of scroll area 1 of window 1")
echo "      from $from to $to"
osascript -l JavaScript - ${from//,/ } ${to//,/ } <<'A'
ObjC.import('CoreGraphics')
function run(a) {
  const [x, y, tx, ty] = a.map(Number)
  const go = (kind, px, py) => $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent(null, kind, { x: px, y: py }, $.kCGMouseButtonLeft))
  go($.kCGEventMouseMoved, x + 150, y + 20); delay(0.3)
  go($.kCGEventLeftMouseDown, x + 150, y + 20); delay(0.5)
  for (let i = 1; i <= 40; i++) { go($.kCGEventLeftMouseDragged, x + 150 + (tx - x) * i / 40, y + 20 + (ty + 3 - y - 20) * i / 40); delay(0.03) }
  delay(0.6); go($.kCGEventLeftMouseUp, tx + 150, ty + 3)
}
A
sleep 1
shot merge-order
ui 'key code 36'; sleep 2
shot merge-save
ui 'key code 36'
check "one file is made" wait_for test -f "$dir/Fusion.pdf"
sleep 1
shot merge-done
"$cli" "$dir/Fusion.pdf" --to txt -o /tmp/fusion.txt
words=$(tr '\n\f' '  ' < /tmp/fusion.txt); echo "      $words"
check "in the order chosen" bash -c "echo '$words' | grep -q 'premier.*second.*dernier'"
osascript -e 'tell application "Muunna" to quit' ; killall Muunna 2>/dev/null

echo "--- right-click for real"
open -R "$dir/guide.md"
sleep 2
spot=$(osascript <<'A'
tell application "Finder"
  activate
  set current view of window 1 to list view
end tell
delay 1
tell application "System Events" to tell process "Finder"
  -- "open -R" has selected the file.
  set p to position of (first row of outline 1 of scroll area 1 of splitter group 1 of splitter group 1 of window 1 whose selected is true)
  return "" & ((item 1 of p) + 60) & " " & ((item 2 of p) + 10)
end tell
A
)
echo "      guide.md is at $spot"
osascript -l JavaScript - $spot <<'A'
ObjC.import('CoreGraphics')
function run(a) {
  const at = { x: Number(a[0]), y: Number(a[1]) }
  for (const kind of [$.kCGEventMouseMoved, $.kCGEventRightMouseDown, $.kCGEventRightMouseUp]) {
    $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent(null, kind, at, $.kCGMouseButtonRight))
    delay(0.2)
  }
}
A
sleep 2
shot finder-menu
osascript -e 'tell application "System Events" to keystroke "Conv"' -e 'delay 1' -e 'tell application "System Events" to key code 124' -e 'delay 1'
shot finder-submenu
n=$(ls "$dir" | wc -l)
osascript -e 'tell application "System Events" to key code 36'
made() { [ "$(ls "$dir" | wc -l)" -gt "$n" ]; }
check "the Finder menu converts" wait_for made
log show --last 3m --style compact --predicate 'process == "MuunnaFinder"' | grep -v "CoreAnalytics\|cfprefsd" | tail -40 | cut -c1-300
ls -la "$dir"
echo "--- long work from the menu"
# FFmpeg makes work that lasts. Installed this late, nothing above sees it.
command -v ffmpeg >/dev/null || brew install --quiet ffmpeg 2>&1 | tail -2
slow=$HOME/long; mkdir -p "$slow"
ffmpeg -v error -y -f lavfi -i testsrc2=s=1920x1080:r=30:d=60 -c:v libx264 -preset ultrafast "$slow/film.mp4"
check "a long video to try" test -f "$slow/film.mp4"
ask() { local to=$1; shift; open "$(python3 -c "import sys,urllib.parse as u; print('muunna://convert?to='+sys.argv[1]+'&'+'&'.join('file='+u.quote(f) for f in sys.argv[2:]))" "$to" "$@")"; }
windows() { local n; n=$(ui 'get count of windows'); case $n in ''|*[!0-9]*) n=0;; esac; echo "$n"; }
shown() { [ "$(windows)" -gt 0 ]; }
hidden() { [ "$(windows)" = 0 ]; }
gone() { ! pgrep -x "$1" >/dev/null; }
made() { find "$slow" -name "$1" | wc -l | tr -d ' '; }

cp samples/guide.md "$slow/"
seen=0; ask pdf "$slow/guide.md"
for _ in $(seq 20); do seen=$((seen + $(windows))); sleep 0.2; done
check "a small file has no window (seen: $seen)" [ "$seen $(made 'guide*.pdf')" = "0 1" ]
check "and the app leaves" wait_for gone Muunna

ask webm "$slow/film.mp4"
check "a long video opens a window" wait_for shown
check "with its name" bash -c "osascript -e 'tell application \"System Events\" to tell process \"Muunna\" to get value of every static text of table 1 of scroll area 1 of window 1' -e 'tell application \"System Events\" to tell process \"Muunna\" to get entire contents of window 1' 2>&1 | grep -q film.mp4"
sleep 1
shot long-video
echo "      FFmpeg runs $(pgrep -x ffmpeg | wc -l) times"
ui 'click button "Annuler" of window 1' >/dev/null
check "Cancel stops it" wait_for gone ffmpeg
sleep 1
shot long-cancelled
check "and leaves nothing behind" [ "$(made '*.webm')$(made '*.part')" = 00 ]
killall Muunna ffmpeg 2>/dev/null; sleep 1; rm -f "$slow"/*.webm "$slow"/.*.part

open "$(python3 -c "import sys,urllib.parse as u; print('muunna://compress?file='+u.quote(sys.argv[1]))" "$slow/film.mp4")"
check "a video made lighter opens it too" wait_for shown
ui 'click button "Annuler" of window 1' >/dev/null
check "with the same Cancel" wait_for gone ffmpeg
sleep 1
check "and nothing left" [ "$(made 'film*')$(made '*.part')" = 10 ]
killall Muunna ffmpeg 2>/dev/null; sleep 1

# Closed by habit, the window does not take the work with it.
ask mkv "$slow/film.mp4"
wait_for shown
ui 'click (first button of window 1 whose subrole is "AXCloseButton")' >/dev/null
check "the window can be closed before the end" [ "$(sleep 1; windows) $(made film.mkv)" = "0 0" ]
check "then the app leaves" bash -c 'for _ in $(seq 450); do pgrep -x Muunna >/dev/null || exit 0; sleep 0.2; done; exit 1'
check "with the video made, once" [ "$(made '*.mkv')" = 1 ]

ffmpeg -v error -y -f lavfi -i "testsrc2=s=3000x2000:r=1:d=60,noise=alls=30:allf=t" "$slow/photo%02d.png"
ask webp "$slow"/photo*.png
check "a batch opens a window" wait_for shown
sleep 1
shot long-batch
all() { [ "$(made 'photo*.webp')" -ge 60 ]; }
wait_for all; sleep 2
check "each file gives one result ($(made 'photo*.webp'))" [ "$(made 'photo*.webp')" = 60 ]
shot long-batch-done
osascript -e 'tell application "Muunna" to quit'; killall Muunna 2>/dev/null; sleep 1

crashes=$(ls ~/Library/Logs/DiagnosticReports 2>/dev/null | grep -i muunna)
[ -n "$crashes" ] && { echo "$crashes"; for c in $crashes; do head -c 6000 ~/Library/Logs/DiagnosticReports/$c; done; }
check "no crash report" [ -z "$crashes" ]
echo "$bad failed"
exit $bad
