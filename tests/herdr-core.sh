#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --features test-support
timeout 60 bwrap --unshare-all --uid 0 --gid 0 --die-with-parent --new-session \
  --clearenv --setenv HOME /root --setenv SHELL /bin/bash --setenv PATH /usr/bin:/bin \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
  --symlink usr/bin /bin --dev /dev --proc /proc --tmpfs /tmp --dir /root --chdir /root \
  --ro-bind "${HERDR_CORE_ARCHIVE:?provide the pinned archive}" /archive \
  --ro-bind "${CARGO_TARGET_DIR:-target}/debug/ai-cli-manager" /manager \
  --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group \
  /bin/bash -seu <<'SCENARIO'
set -o pipefail
umask 077
r=/tmp/fixture
export AI_CLI_MANAGER_TEST_ROOT=$r
mkdir -p "$r"/{root,bin,mnt/user/appdata,var/log/plugins,proc,usr/local/sbin}
echo ai-cli-manager-fixture-v1 > "$r/.ai-cli-manager-fixture"
touch "$r"/{.storage-mounted,var/log/plugins/ai-cli-manager.plg}
ln -s /manager "$r/usr/local/sbin/ai-cli-manager"
for p in sha256sum tar gzip bash sh; do ln -s "/usr/bin/$p" "$r/bin/"; done
echo 'exit 0' >"$r/bin/update_cron"
cat >"$r/bin/curl" <<'CURL'
#!/bin/sh
while [ "$1" != "--output" ]; do shift; done
cp /archive "$2"
CURL
chmod 700 "$r/bin/"{curl,update_cron}
cp /proc/meminfo "$r/proc"
/manager __internal herdr enable --confirm | jq -e .enqueued
for attempt in {1..100}; do
  if /manager status --json | jq -e ".herdr.ready" >/dev/null; then break; fi
  sleep 0.05
done
/manager status --json | jq -e '.herdr.ready'
core="$r/run/ai-cli-manager/herdr"
store="$r/mnt/user/appdata/herdr-core"
status() {
  echo '{"jsonrpc":"2.0","method":"server.status","params":{},"id":1}' |
    "$r/root/.local/bin/herdr-core" connect | jq -er '.result.pid'
}
pid=$(status)
/manager __internal herdr-worker start
test "$pid" = "$(status)"
id=$(jq -er .identity.id "$store/state.json")
HC_SESSION=aim HC_SOCKET="$core/core.sock" "$core/hc" run --bg --name disposable -- /bin/sleep 30 >/dev/null
if /manager __internal herdr-worker disable; then exit 1; fi
test "$pid" = "$(status)"
/manager __internal shutdown --budget-milliseconds 8000
test ! -e "$core/server.json"
test ! -e "$core/live"
if compgen -G "$core/stopped-*" >/dev/null; then exit 1; fi
mv "$core" "$r/old-runtime"
mv "$r/bin/curl" "$r/offline"
mv "$r/run/ai-cli-manager/stopping" "$r/stopped"
/manager __internal herdr-worker start
test "$pid" != "$(status)"
test "$id" = "$(jq -er .id "$core/live/state/herdr-core/aim/core.json")"
/manager __internal herdr-worker disable
test ! -e "$r/root/.local/bin/herdr-core"
/manager status --json | jq -e '.herdr.enabled == false'
SCENARIO
