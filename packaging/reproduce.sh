#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ -z $(git status --porcelain) ]] || { echo 'Use a clean checkout' >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git clone --quiet --local --no-checkout . "$work/rebuild"
git -C "$work/rebuild" checkout --quiet --detach "$(git rev-parse HEAD)"
(
  cd "$work/rebuild"
  umask 077
  unset CARGO_TARGET_DIR
  packaging/build.sh
)
cmp dist/SHA256SUMS "$work/rebuild/dist/SHA256SUMS"
python3 packaging/release.py verify dist
