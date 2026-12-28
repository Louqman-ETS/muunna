#!/bin/bash
# Saves on disks of every kind, with the real program.
set -u; export ROOT=$PWD
cli=$PWD/target/release/muunna; bad=0
check() { local n=$1; shift; if "$@"; then echo "PASS  $n"; else echo "FAIL  $n"; bad=$((bad+1)); fi; }
sips -Z 2000 samples/photo.png --out /tmp/big.png >/dev/null 2>&1 || cp samples/photo.png /tmp/big.png
"$cli" /tmp/big.png --to bmp -o /tmp/ref.bmp; size=$(stat -f %z /tmp/ref.bmp); echo "reference: $size bytes"
sw_vers -productVersion
dirs="/tmp/plain"; mkdir -p /tmp/plain
i=0
for fs in "ExFAT" "MS-DOS FAT32" "HFS+" "APFS"; do
  i=$((i+1)); hdiutil create -quiet -size 300m -fs "$fs" -volname V$i /tmp/v$i.dmg && hdiutil attach -quiet /tmp/v$i.dmg && dirs="$dirs /Volumes/V$i"
done
mount | grep /Volumes/V
for d in $dirs; do
  echo "--- $d"
  cd "$d"; cp /tmp/big.png big.png; cp "$ROOT"/samples/{rapport.docx,guide.md} .
  before=$(shasum big.png rapport.docx guide.md)
  for n in 1 2 3; do "$cli" big.png --to bmp >/dev/null || echo "code $?"; done
  check "three in a row" cmp -s big.bmp /tmp/ref.bmp
  check "second" cmp -s "big (2).bmp" /tmp/ref.bmp
  check "third" cmp -s "big (3).bmp" /tmp/ref.bmp
  mkdir all; cp big.png all/; pids=
  for n in $(seq 12); do "$cli" all/big.png --to bmp >/dev/null & pids="$pids $!"; done; codes=0; for p in $pids; do wait $p || codes=$((codes+1)); done
  good=0; for f in all/*.bmp; do cmp -s "$f" /tmp/ref.bmp && good=$((good+1)); done
  check "twelve programs at once: $good good files, $codes errors" [ "$good$codes" = 120 ]
  rm -r all
  mkdir "guide.pdf"; "$cli" guide.md --to pdf >/dev/null; check "a folder has the name" test -s "guide (2).pdf"
  "$cli" rapport.docx --to md >/dev/null; check "a document and its pictures" test -s rapport.md; ls | grep -i images
  "$cli" rapport.docx guide.md --to docx >/dev/null 2>&1; "$cli" guide.md rapport.docx --to pdf >/dev/null; check "two at once" test -s rapport.pdf
  check "no temporary file left" bash -c '! ls -A | grep -iE "^\.[^.].*(muunna|tmp|part)|\.tmp|\.part"'
  check "originals intact" [ "$before" = "$(shasum big.png rapport.docx guide.md)" ]
  ls -A | tr '\n' '|'; echo
  if [ "$d" != /tmp/plain ]; then
    rm -f *.bmp
    free=$(df -k . | awk 'NR==2{print $4}'); fill=$((free - size * 3 / 2048)); dd if=/dev/zero of=fill bs=1024 count=$fill 2>/dev/null; sync
    df -k . | awk 'NR==2{print "      free, in KB: " $4}'
    "$cli" big.png --to bmp; code=$?
    if [ -e big.bmp ]; then check "nearly full disk: whole file (code $code)" cmp -s big.bmp /tmp/ref.bmp; else check "nearly full disk: a clear refusal (code $code) and no half file" [ $code != 0 ]; fi
    ls -A | tr '\n' '|'; echo
  fi
  cd "$ROOT"
done
echo "$bad failed"; exit $bad
