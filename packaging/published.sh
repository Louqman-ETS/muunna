#!/bin/bash
# After a release: finds and downloads it from GitHub like the app of any user, with an app that believes it is 0.0.1.
#   published.sh build   makes the program that does it, in target/published
#   published.sh try     runs it
set -euo pipefail
cd "$(dirname "$0")/.."
to=target/published
if [ "$1" = build ]; then
  rm -rf $to; mkdir -p $to
  target=(); if [ "$(uname)" = Darwin ]; then target=(--target "$(uname -m | sed s/arm64/aarch64/)-apple-darwin"); fi
  program=$(MUUNNA_AS=0.0.1 cargo test --release --locked ${target[@]+"${target[@]}"} -p muunna-app --lib --no-run --message-format json |
    sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1)
  program=${program//\\\\//}
  cp "$program" $to/try.exe
  # On Windows the program needs the libraries put there by the build.
  cp target/release/*.dll $to/ 2>/dev/null || true
  ls -l $to
  exit
fi
chmod +x $to/try.exe
for n in 1 2 3; do
  if $to/try.exe --ignored --nocapture real_repository 2>&1 | tee $to/said.txt; then exit; fi
  # GitHub counts the questions asked without a key by address, and these machines share theirs.
  grep -q "GitHub: 403" $to/said.txt || exit 1
  reset=$(curl -s https://api.github.com/rate_limit | sed -n 's/.*"reset": *\([0-9]*\).*/\1/p' | sort -n | tail -1)
  wait=$((${reset:-0} - $(date +%s) + 20))
  [ $wait -gt 20 ] && [ $wait -lt 3700 ] || wait=300
  echo "GitHub refuses this shared machine for now: again in $wait s"
  sleep $wait
done
echo "::error::GitHub refused this shared machine each time. The release is online, but this check could not be done."
exit 1
