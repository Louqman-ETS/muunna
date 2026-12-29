#!/bin/bash
# Makes the programs that update.sh starts from, which look for updates on a local server:
#   target/old/first   this version, which believes it is 0.0.1
#   target/old/last    the last release, whose name is in target/old/last/version
# Both, or only the one named.
set -euo pipefail
cd "$(dirname "$0")/../.."
target=$(uname -m | sed s/arm64/aarch64/)-apple-darwin
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MUUNNA_API=http://127.0.0.1:8127 MACOSX_DEPLOYMENT_TARGET=11.0

for one in ${1:-first last}; do
  rm -rf "target/old/$one"; mkdir -p "target/old/$one"
  if [ "$one" = first ]; then
    MUUNNA_AS=0.0.1 cargo build --release --locked --target "$target" -p muunna-app --bin muunna-app
  else
    last=$(git ls-remote --tags --sort=-v:refname origin 'v*' | sed 's|.*/||' | grep -E '^v[0-9.]+$' | grep -vx "v$version" | head -1)
    echo "$last" > target/old/last/version
    git worktree remove --force target/last 2>/dev/null || true
    git fetch --quiet --depth 1 origin tag "$last"
    git worktree add --quiet target/last "$last"
    cargo build --release --locked --manifest-path target/last/Cargo.toml --target-dir target --target "$target" -p muunna-app --bin muunna-app
    git worktree remove --force target/last
  fi
  cp "target/$target/release/muunna-app" "target/old/$one/"
done
