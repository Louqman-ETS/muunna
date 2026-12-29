#!/bin/bash
# Tries what the window offers when FFmpeg is missing: without Homebrew, with a Homebrew that fails or has nothing
# ready, stopped, then for real. Run it after smoke.sh.
# Meant for a throwaway machine: it installs FFmpeg. Pictures go to dist/shots.
set -u
cd "$(dirname "$0")/../.."
bad=0
check() { # name, command…
  local name=$1; shift
  if "$@"; then echo "PASS  $name"; else echo "FAIL  $name"; bad=$((bad + 1)); fi
}
wait_for() { for _ in $(seq 100); do "$@" && return 0; sleep 0.2; done; return 1; }
shot() {
  screencapture -x "dist/shots/$1.png" || return
  if [ -n "${SHOTS_IN_LOG:-}" ]; then
    sips -Z 1400 -s format jpeg -s formatOptions 60 "dist/shots/$1.png" --out /tmp/shot.jpg >/dev/null
    echo "SHOT $1 $(base64 -i /tmp/shot.jpg | tr -d '\n')"
  fi
}
click() { # x y
  osascript -l JavaScript - "$1" "$2" <<'A' >/dev/null
ObjC.import('CoreGraphics')
function run(a) {
  const at = { x: Number(a[0]), y: Number(a[1]) }
  for (const kind of [$.kCGEventMouseMoved, $.kCGEventLeftMouseDown, $.kCGEventLeftMouseUp]) {
    $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent(null, kind, at, $.kCGMouseButtonLeft))
    delay(0.2)
  }
}
A
}
mkdir -p dist/shots
defaults write -g AppleLanguages -array fr-CA
app=/Applications/Muunna.app
brew=/opt/homebrew/bin/brew
if command -v ffmpeg >/dev/null; then echo "FFmpeg is already on this machine: nothing to try."; exit 1; fi

dir="$HOME/Desktop/sans ffmpeg"
mkdir -p "$dir"
cp samples/film.mp4 samples/photo.png "$dir/"
what="FFmpeg est un programme gratuit"
# Every text and button of the app, one a line.
texts() {
  osascript <<'A'
set out to ""
tell application "System Events" to tell process "Muunna"
  repeat with i from 1 to (count of windows)
    repeat with e in (get entire contents of window i)
      try
        set k to class of e
        if k is static text then set out to out & (value of e) & linefeed
        if k is button then set out to out & (name of e) & linefeed
      end try
    end repeat
  end repeat
end tell
return out
A
}
says() { texts | grep -F -- "$1" | head -1 | sed 's/^/      says: /' | grep .; }
silent() { local t; t=$(texts); [ -n "$t" ] && ! grep -qF -- "$1" <<< "$t"; }
press() { # the name of a button, clicked with the mouse
  local at
  at=$(osascript - "$1" <<'A'
on run a
  tell application "System Events" to tell process "Muunna"
    repeat with i from 1 to (count of windows)
      repeat with e in (get entire contents of window i)
        try
          if class of e is button and name of e is (item 1 of a) then
            set p to position of e
            set s to size of e
            return "" & ((item 1 of p) + (item 1 of s) / 2) & " " & ((item 2 of p) + (item 2 of s) / 2)
          end if
        end try
      end repeat
    end repeat
  end tell
end run
A
)
  if [ -z "$at" ]; then echo "      not on screen: $1"; return 1; fi
  click ${at//,/.}
  sleep 1
}
start() { open -a $app "$@"; wait_for pgrep -x Muunna >/dev/null; sleep 3; }
leave() { osascript -e 'tell application "Muunna" to quit' 2>/dev/null; killall Muunna 2>/dev/null; sleep 1; }
long_wait() { local n=$1; shift; for _ in $(seq "$n"); do "$@" && return 0; sleep 1; done; return 1; }

echo "--- only for the files that need it"
start "$dir/photo.png"
check "nothing about FFmpeg for a picture" silent "$what"
leave

echo "--- without Homebrew"
sudo mv $brew $brew.off
start "$dir/film.mp4"
check "the window explains FFmpeg" says "$what"
check "the file says it as well" says "MP4 · demande FFmpeg"
shot ffmpeg-offered
press "Installer FFmpeg…"
check "the question names the page" says "page de téléchargement"
check "the question says whose it is" says "avec sa propre licence"
shot ffmpeg-ask-page
press "Ouvrir la page de FFmpeg"
check "the browser opens" wait_for pgrep -x Safari
sleep 4
shot ffmpeg-page
killall Safari; open -a $app; sleep 1
press "Vérifier à nouveau"
check "still missing, and said so" says "FFmpeg reste introuvable"
check "the file is still there" says "film.mp4"
shot ffmpeg-not-found

echo "--- a Homebrew that has nothing ready for this Mac"
printf '#!/bin/sh\n[ "$1" = --cache ] || touch /tmp/built\necho /tmp/ffmpeg-9.tar.xz\n' | sudo tee $brew >/dev/null; sudo chmod 755 $brew
leave; start "$dir/film.mp4"
press "Installer FFmpeg…"; press "Installer"
check "it is not built for an hour" long_wait 10 says "Homebrew n’a pas de FFmpeg prêt pour ce Mac"
check "nor started" test ! -e /tmp/built
shot ffmpeg-not-ready
sudo mv -f $brew.off $brew
leave

echo "--- with Homebrew"
start "$dir/film.mp4"
id=$(pgrep -x Muunna)
press "Installer FFmpeg…"
check "the question names Homebrew and the Internet" says "Homebrew téléchargera FFmpeg sur Internet"
shot ffmpeg-ask
press "Annuler"
sleep 1
check "a no installs nothing" bash -c '! pgrep -f "brew.* install" >/dev/null'
owner=$(stat -f %Su:%Sg /opt/homebrew/Cellar)
sudo chown root:wheel /opt/homebrew/Cellar
press "Installer FFmpeg…"; press "Installer"
check "a refusal is explained" long_wait 60 says "FFmpeg n’a pas pu être installé"
sudo chown "$owner" /opt/homebrew/Cellar
check "the list is as it was" says "MP4 · demande FFmpeg"
shot ffmpeg-failed
sudo cp /etc/hosts /tmp/hosts
printf '\n127.0.0.1 ghcr.io\n' | sudo tee -a /etc/hosts >/dev/null; sudo dscacheutil -flushcache
press "Installer FFmpeg…"; press "Installer"
check "so is a network that does not answer" long_wait 90 says "Internet ne répond pas"
sudo cp /tmp/hosts /etc/hosts; sudo dscacheutil -flushcache

press "Installer FFmpeg…"; press "Installer"
check "the window says that it works on it" says "Installation de FFmpeg"
press "Annuler"
check "it can be stopped" long_wait 15 says "Installation annulée."
check "nothing goes on" bash -c '! pgrep -f "brew.* install" >/dev/null'
check "the list is as it was after a stop" says "MP4 · demande FFmpeg"

press "Installer FFmpeg…"; press "Installer"
SECONDS=0; shot ffmpeg-installing
check "the explanation leaves" long_wait 240 silent "$what"
echo "      after $SECONDS s"
shot ffmpeg-installed
ls -l /opt/homebrew/bin/ff*
check "the same Muunna, not started again" [ "$id" = "$(pgrep -x Muunna)" ]
press "Convertir"
done_() { [ "$(ls "$dir" | grep -c '^film')" -gt 1 ]; }
check "the file that waited is converted" long_wait 60 done_
sleep 1
shot ffmpeg-converted
leave

echo "--- with FFmpeg"
start "$dir/film.mp4"
check "nothing to explain any more" silent "$what"
leave
cli=target/aarch64-apple-darwin/release/muunna
if [ -x $cli ]; then
  for to in mp3 m4a wav flac opus aiff mov mkv webm avi gif; do
    check "film.mp4 -> $to" $cli "$dir/film.mp4" --to $to -o /tmp/ffmpeg-$to
  done
  # The FFmpeg of Homebrew has no Vorbis encoder.
  $cli "$dir/film.mp4" --to ogg -o /tmp/ffmpeg-ogg || echo "      no ogg"
fi
echo "$bad failed"
exit $bad
