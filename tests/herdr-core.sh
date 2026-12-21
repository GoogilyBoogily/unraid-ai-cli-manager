#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
cargo build --locked --features test-support
# Cargo can replace the bind mount source while a worker resolves /proc/self/exe.
cp "${CARGO_TARGET_DIR:-target}/debug/ai-cli-manager" "$lab/manager"
rustc --edition 2024 tests/fixtures/recovery_agent.rs -o "$lab/recovery-agent"
timeout 90 bwrap --unshare-all --uid 0 --gid 0 --die-with-parent --new-session \
  --clearenv --setenv HOME /root --setenv SHELL /bin/bash --setenv PATH /usr/bin:/bin \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
  --symlink usr/bin /bin --dev /dev --proc /proc --tmpfs /tmp --dir /root --chdir /root \
  --ro-bind "${HERDR_CORE_ARCHIVE:?provide the pinned archive}" /archive \
  --ro-bind "$lab/manager" /manager \
  --ro-bind "$lab/recovery-agent" /agent \
  --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group \
  --cap-add CAP_SYS_ADMIN --cap-add CAP_SETPCAP /bin/bash -ec '
    # Only this disposable namespace needs mount privileges. Drop them
    # before running any manager, vendor or fixture code.
    mkdir -p /tmp/fixture/run
    mount -t tmpfs -o noexec,nosuid,nodev tmpfs /tmp/fixture/run
    exec setpriv --bounding-set=-all --inh-caps=-all --ambient-caps=-all /bin/bash -seu
  ' <<'SCENARIO'
set -o pipefail
umask 077
r=/tmp/fixture
export AI_CLI_MANAGER_TEST_ROOT=$r
findmnt -T "$r/run" -no OPTIONS | grep -qw noexec
grep -Eq '^CapEff:[[:space:]]+0+$' /proc/self/status
trap 'if test -f "$r/run/ai-cli-manager/shutdown-errors.json"; then cat "$r/run/ai-cli-manager/shutdown-errors.json"; fi' EXIT
mkdir -p "$r"/{root,bin,mnt/user/appdata,var/log/plugins,proc,usr/local/sbin}
echo ai-cli-manager-fixture-v1 > "$r/.ai-cli-manager-fixture"
touch "$r"/{.storage-mounted,var/log/plugins/ai-cli-manager.plg}
ln -s /manager "$r/usr/local/sbin/ai-cli-manager"
for p in rsync sha256sum tar gzip bash sh; do ln -s "/usr/bin/$p" "$r/bin/"; done
echo 'exit 0' >"$r/bin/update_cron"
cat >"$r/bin/curl" <<'CURL'
#!/bin/sh
while [ "$1" != "--output" ]; do shift; done
cp /archive "$2"
CURL
chmod 700 "$r/bin/"{curl,update_cron}
cp /proc/meminfo "$r/proc"
# Older versions let users grant recovery before installing Core.
mkdir -p "$r/boot/config/plugins/ai-cli-manager"
echo '{"backup_interval_minutes":15,"claude":{"enabled":false,"initialized":false,"automatic_updates":true,"allow_root_recovery":true},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}' > "$r/boot/config/plugins/ai-cli-manager/settings.json"
/manager __internal herdr enable --confirm | jq -e .enqueued
for attempt in {1..100}; do
  if /manager status --json | jq -e ".herdr.ready" >/dev/null; then break; fi
  sleep 0.05
done
/manager status --json | jq -e '.herdr.ready and .tools.claude.settings.allow_root_recovery != true'
core="$r/run/ai-cli-manager/herdr"
store="$r/mnt/user/appdata/herdr-core"
status() {
  echo '{"jsonrpc":"2.0","method":"server.status","params":{},"id":1}' |
    "$r/root/.local/bin/herdr-core" connect | jq -er '.result.pid'
}
pid=$(status)
# A real client waits for replies without closing stdin. Use pipes on both
# sides, just as sshd does, and bound the entire relay even on a stalled read.
coproc LINK { exec timeout 10 "$r/root/.local/bin/herdr-core" connect; }
link_pid=$LINK_PID
input=${LINK[1]}
for id in 21 22; do
  printf '{"jsonrpc":"2.0","method":"server.status","params":{},"id":%s}\n' "$id" >&"$input"
  read -r -t 3 reply <&"${LINK[0]}"
  jq -e --argjson id "$id" --argjson pid "$pid" '.id==$id and .result.pid==$pid' <<<"$reply"
done
exec {input}>&-
wait "$link_pid"
binary="$r/root/.ai-cli-manager/herdr/hc"
test "$(readlink "/proc/$pid/exe")" = "$binary"
test "$(stat -c %a "$binary")" = 700
test ! -e "$core/hc"
ln -s /bin/true "$r/bin/logger"
cat >"$r/bin/notify" <<'NOTIFY'
#!/bin/sh
echo "$@" >> /tmp/notifications
NOTIFY
chmod 700 "$r/bin/notify"
mkdir -p "$r/root/.claude/projects/test" "$r/root/.local/share/claude/versions" "$r/project space"
cp /agent "$r/root/.local/share/claude/versions/1.0.0"
ln -s ../share/claude/versions/1.0.0 "$r/root/.local/bin/claude"
touch "$r/root/.claude-persist-restored"
echo '{}' >"$r/root/.claude/settings.json"
echo '{"token":"synthetic"}' >"$r/root/.claude/.credentials.json"
echo '{"sessionId":"abc-123","cwd":"/project space"}' >"$r/root/.claude/projects/test/abc-123.jsonl"
job=$(/manager __internal initialize --tool claude | jq -er .job_identifier)
for attempt in {1..120}; do
  state=$(/manager __internal job --identifier "$job" | jq -r .state)
  if test "$state" = succeeded; then break; fi
  sleep .05
done
test "$state" = succeeded
/manager __internal settings <<'OPTIONS'
{"diagnostics":{"saves":true,"updates":true,"initialization":true,"recovery":true,"persistent":false,"size_kib":16,"files":2,"session_summaries":true,"cooldown_minutes":60,"minimum_severity":"normal"}}
OPTIONS
journal="$r/mnt/user/appdata/claude-code/session-recovery.json"
await_active(){
 for attempt in {1..150}; do
   if test -f "$journal" && jq -e '.records["abc-123"].intent=="active"' "$journal" >/dev/null; then return; fi
   sleep .1
 done
 /manager status --json | jq '{herdr,recovery_warning,agent:.tools.claude|{errors,readiness,accepting_sessions,session_warning}}'
 cat "$journal"
 exit 1
}
HC_SESSION=aim HC_SOCKET="$core/core.sock" "$binary" run --bg --name lab-agent --cwd "$r/project space" -- "$r/root/.local/bin/claude" >/dev/null
await_active
session() { /manager session <<<"$1"; }
session '{"action":"organize","tool":"claude","id":"abc-123","name":"Research","group":"Labs"}'
if session '{"action":"stop","tool":"claude","id":"abc-123","instance":"external","confirm":true}'; then exit 1; fi
! grep -q DO_NOT_STORE "$journal"
test "$(wc -l </tmp/launches)" -eq 1
/manager __internal herdr-worker start
test "$pid" = "$(status)"
id=$(jq -er .identity.id "$store/state.json")
HC_SESSION=aim HC_SOCKET="$core/core.sock" "$binary" run --bg --name disposable -- /bin/sleep 30 >/dev/null
if /manager __internal herdr-worker disable; then exit 1; fi
test "$pid" = "$(status)"
/manager __internal shutdown --budget-milliseconds 8000
jq -e '.records["abc-123"].intent=="pending"' "$journal"
test ! -e "$core/server.json"
test ! -e "$core/live"
if compgen -G "$core/stopped-*" >/dev/null; then exit 1; fi
mv "$core" "$r/run/old-runtime"
mv "$binary" "$r/old-hc"
mv "$r/bin/curl" "$r/offline"
mv "$r/run/ai-cli-manager/stopping" "$r/stopped"
/manager __internal herdr-worker start
test "$pid" != "$(status)"
cmp "$binary" "$r/old-hc"
test "$(readlink "/proc/$(status)/exe")" = "$binary"
test "$id" = "$(jq -er .id "$core/live/state/herdr-core/aim/core.json")"
/manager __internal watchdog
# Core is online. Let the monitor reconcile across multiple ticks with no opt-in.
sleep 5
/manager status --json | jq -e '.monitor_running and .herdr.ready and .tools.claude.accepting_sessions and .tools.claude.root_recovery_consent_required'
jq -e '.records["abc-123"].intent=="pending"' "$journal"
test "$(wc -l </tmp/launches)" -eq 1
if echo '{"tool":"pi","allow_root_recovery":true}' | /manager __internal settings; then exit 1; fi
echo '{"tool":"claude","allow_root_recovery":true}' | /manager __internal settings
/manager status --json | jq -e '.tools.claude.root_recovery_consent_required == false and .tools.codex.root_recovery_consent_required'
await_active
test "$(wc -l </tmp/launches)" -eq 2
grep -Fx '["--resume", "abc-123"]' /tmp/launches
test ! -e /tmp/replayed
/manager __internal shutdown --budget-milliseconds 8000
mv "$r/project space" "$r/moved"
touch /tmp/remapped
mv "$r/run/ai-cli-manager/stopping" "$r/stopped-again"
/manager __internal herdr-worker start
/manager __internal watchdog
for attempt in {1..100}; do
  if jq -e '.records["abc-123"].delay>0' "$journal" >/dev/null; then break; fi
  sleep .1
done
jq -e '.records["abc-123"].delay>0' "$journal"
test ! -e "$r/project space"
test "$(wc -l </tmp/launches)" -eq 2
if /manager recovery remap --tool claude --session-id abc-123 --cwd /moved; then exit 1; fi
/manager recovery remap --tool claude --session-id abc-123 --cwd /moved --confirm
await_active
test "$(wc -l </tmp/launches)" -eq 3
stop_owned(){
 local instance
 instance=$(/manager sessions --tool claude --json | jq -er --arg id "$1" '.sessions[]|select(.session_id==$id).recovery.instance')
 if session "$(jq -nc --arg id "$1" '{action:"stop",tool:"claude",id:$id,instance:"stale",confirm:true}')"; then exit 1; fi
 session "$(jq -nc --arg id "$1" --arg instance "$instance" '{action:"stop",tool:"claude",id:$id,instance:$instance,confirm:true}')"
 jq -e --arg id "$1" '.records[$id].intent=="closed"' "$journal"
}
jq -e '.records["abc-123"] | .alias=="Research" and .group=="Labs"' "$journal"
stop_owned abc-123
# Turning automatic recovery off leaves manual Resume and Create available.
echo '{"tool":"claude","allow_root_recovery":false}' | /manager __internal settings
session '{"action":"resume","tool":"claude","id":"abc-123","confirm":true}'
await_active
test "$(wc -l </tmp/launches)" -eq 4
session '{"action":"create","tool":"claude","cwd":"/moved","model":"lab","effort":"high","confirm":true}'
for attempt in {1..100}; do
 if jq -e '.records["new-123"].intent=="active"' "$journal" >/dev/null; then break; fi
 sleep .1
done
grep -Fx '["--model", "lab", "--effort", "high"]' /tmp/launches
stop_owned new-123
stop_owned abc-123
# The restricted profile explicitly overrides auto without editing user settings.
settings="$r/root/.claude/settings.local.json"
echo '{"permissions":{"defaultMode":"auto"}}' >/tmp/auto.json
cp /tmp/auto.json "$settings"
if session '{"action":"create","tool":"claude","cwd":"/moved","confirm":true}'; then exit 1; fi
if session '{"action":"resume","tool":"claude","id":"abc-123","confirm":true}'; then exit 1; fi
session '{"action":"create","tool":"claude","cwd":"/moved","restricted":true,"confirm":true}'
for attempt in {1..100}; do
 if jq -e '.records["plan-123"].intent=="active"' "$journal" >/dev/null; then break; fi
 sleep .1
done
grep -Fx '["--permission-mode", "plan"]' /tmp/launches
jq -e '.records["plan-123"].preferences.restricted' "$journal"
stop_owned plan-123
session '{"action":"resume","tool":"claude","id":"abc-123","restricted":true,"confirm":true}'
await_active
jq -e '.records["abc-123"].preferences.restricted' "$journal"
/manager sessions --tool claude --json | jq -e '.sessions[] | select(.session_id=="abc-123") | .resume=="claude --resume abc-123 --permission-mode plan"'
grep -Fx '["--resume", "abc-123", "--permission-mode", "plan"]' /tmp/launches
cmp /tmp/auto.json "$settings"
test "$(grep -c 'Agent session recovery' /tmp/notifications)" -eq 1
grep -q '1 resumed' /tmp/notifications
! grep -Eq 'abc-123|project space|/moved|DO_NOT_STORE' /tmp/notifications
jq -e '.resumed>=1' "$r/run/ai-cli-manager/session-summary.json"
# After opt-in, Core must restore the same restricted argv without supplying input.
echo '{"tool":"claude","allow_root_recovery":true}' | /manager __internal settings
/manager __internal shutdown --budget-milliseconds 8000
jq -e '.records["abc-123"] | .intent=="pending" and .preferences.restricted' "$journal"
# Simulate loss of both RAM homes and the manager runtime. The lab keeps
# its kernel boot ID. Only the mounted generation and journal can restore
# the agent, credentials, transcript, session preferences and Core identity.
mv "$r/root" "$r/old-root"
mv "$r/run/ai-cli-manager" "$r/old-manager"
mkdir "$r/root"
test ! -e "$r/bin/curl"
if /manager __internal herdr-worker start 2>/tmp/early-start; then exit 1; fi
jq -e '.code=="waiting_for_agents"' /tmp/early-start
test ! -e "$core/server.json"
job=$(/manager restore --tool claude --json | jq -er .jobs[0].receipt.job_identifier)
for attempt in {1..120}; do
  state=$(/manager __internal job --identifier "$job" | jq -r .state)
  if test "$state" = succeeded; then break; fi
  if test "$state" = failed; then /manager __internal job --identifier "$job"; exit 1; fi
  sleep .05
done
test "$state" = succeeded
test -f "$r/root/.claude-persist-restored"
cmp /agent "$r/root/.local/bin/claude"
for file in .credentials.json projects/test/abc-123.jsonl; do
  cmp "$r/old-root/.claude/$file" "$r/root/.claude/$file"
done
/manager __internal herdr-worker start
/manager __internal watchdog
await_active
test "$id" = "$(jq -er .id "$core/live/state/herdr-core/aim/core.json")"
test "$(grep -Fxc '["--resume", "abc-123", "--permission-mode", "plan"]' /tmp/launches)" -eq 2
test "$(wc -l </tmp/launches)" -eq 8
cmp /tmp/auto.json "$settings"
/manager recovery dismiss --tool claude --session-id abc-123 --confirm
# Codex can reach idle without emitting SessionStart until the next turn.
c="$r/root/.codex"
release="$c/packages/standalone/releases/1.0.0-x86_64-unknown-linux-musl"
mkdir -p "$release"/{bin,codex-path,codex-resources} "$c"/{sessions,thread-writer-locks}
for name in bin/codex bin/codex-code-mode-host bin/codex-exec-server codex-path/rg codex-resources/bwrap; do
  cp /agent "$release/$name"
done
echo '{"layoutVersion":1,"version":"1.0.0","entrypoint":"bin/codex","execServer":"bin/codex-exec-server"}' >"$release/codex-package.json"
ln -s "$release" "$c/packages/standalone/current"
ln -s "$c/packages/standalone/current/bin/codex" "$r/root/.local/bin/codex"
touch "$r/root/.codex-persist-restored" "$c/config.toml"
echo '{"OPENAI_API_KEY":"synthetic"}' >"$c/auth.json"
echo '{"type":"session_meta","payload":{"id":"thread-123","cwd":"/moved"}}' >"$c/sessions/rollout-lab-thread-123.jsonl"
codex_job(){
  local job state
  job=$("$@" | jq -er '.job_identifier // .jobs[0].receipt.job_identifier')
  for attempt in {1..120}; do
    state=$(/manager __internal job --identifier "$job")
    if jq -e '.state=="succeeded"' <<<"$state" >/dev/null; then return; fi
    sleep .1
  done
  echo "$state"
  exit 1
}
codex_job /manager __internal initialize --tool codex
cj="$r/mnt/user/appdata/codex/session-recovery.json"
codex_active(){
  for attempt in {1..120}; do
    if test -f "$cj" && jq -e '.records["thread-123"].intent=="active"' "$cj" >/dev/null; then return; fi
    sleep .1
  done
  cat "$cj"
  exit 1
}
codex_stop(){
  local instance
  instance=$(/manager sessions --tool codex --json | jq -er '.sessions[0] | select(.state=="running") | .recovery.instance')
  session "$(jq -nc --arg instance "$instance" '{action:"stop",tool:"codex",id:"thread-123",instance:$instance,confirm:true}')"
  jq -e '.records["thread-123"].intent=="closed"' "$cj"
  jq -e '.sessions[0] | .session_id=="thread-123" and .state=="closed"' "$c/.ai-cli-manager-sessions.json"
  /manager sessions --tool codex --json | jq -e '.sessions[0] | .state=="closed" and .recovery.intent=="closed" and .recovery.instance==null'
}
session '{"action":"create","tool":"codex","cwd":"/moved","restricted":true,"confirm":true}'
codex_active
codex_job /manager backup --tool codex --json
codex_stop
session '{"action":"resume","tool":"codex","id":"thread-123","restricted":true,"confirm":true}'
for step in lock open; do
  for attempt in {1..60}; do test ! -f "/tmp/wait-$step" || break; sleep .1; done
  test -f "/tmp/wait-$step"
  sleep 3
  jq -e '.records["thread-123"] | .intent=="claimed" and (.acknowledged != true)' "$cj"
  touch "/tmp/go-$step"
done
codex_active
jq -e '.records["thread-123"] | .acknowledged and .preferences.restricted' "$cj"
codex_stop
/manager __internal shutdown --budget-milliseconds 8000
jq -e '.records["abc-123"].intent=="dismissed"' "$journal"
test -f "$r/root/.claude/projects/test/abc-123.jsonl"
test ! -e /tmp/replayed
mv "$r/run/ai-cli-manager/stopping" "$r/stopped-last"
/manager __internal herdr-worker disable
test ! -e "$r/root/.local/bin/herdr-core"
/manager status --json | jq -e '.herdr.enabled == false and .tools.claude.settings.allow_root_recovery != true'
SCENARIO
