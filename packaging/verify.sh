#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export RUST_TEST_THREADS=${RUST_TEST_THREADS:-2}
cargo fmt --all --check
for variant in '--features=test-support' '--no-default-features'; do
  cargo clippy --locked --all-targets "$variant" -- -D warnings
  cargo test --locked "$variant"
done
for page in unraid/include/*.php unraid/CommandLineTools.page; do
  "${AI_CLI_MANAGER_PHP:-php}" -n -l "$page"
done
node --check unraid/scripts/settings.js
bash -n packaging/build.sh
bash -n packaging/reproduce.sh
python3 tests/release.py
for entry in unraid/event/* unraid/plugin-post-hook; do sh -n "$entry"; done
packaging/build.sh
(cd dist && sha256sum --check SHA256SUMS)
cargo test --locked --features test-support --test packaging -- --include-ignored
