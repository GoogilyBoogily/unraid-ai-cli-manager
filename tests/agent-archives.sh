#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
cargo build --locked --features test-support
# Cargo can replace the bind mount source while a worker resolves /proc/self/exe.
cp "${CARGO_TARGET_DIR:-target}/debug/ai-cli-manager" "$lab/manager"
timeout 180 bwrap --unshare-all --uid 0 --gid 0 --die-with-parent --new-session \
  --clearenv --setenv HOME /root --setenv SHELL /bin/bash --setenv PATH /usr/bin:/bin \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
  --symlink usr/bin /bin --dev /dev --proc /proc --tmpfs /tmp --dir /root --chdir /root \
  --ro-bind "${AGENT_ARCHIVES:?directory of pinned agent archives}" /archives \
  --ro-bind "$lab/manager" /manager \
  --tmpfs /usr/local \
  --ro-bind "$(command -v hc)" /hc \
  --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group \
  /bin/bash -seu <<'SCENARIO'
set -o pipefail
umask 077
r=/tmp/fixture
export AI_CLI_MANAGER_TEST_ROOT=$r
mkdir -p "$r"/{root,bin,mnt/user/appdata,var/log/plugins,proc,usr/local/sbin}
echo ai-cli-manager-fixture-v1 > "$r/.ai-cli-manager-fixture"
touch "$r"/{.storage-mounted,var/log/plugins/ai-cli-manager.plg}
mkdir -p /usr/local/sbin
ln -s /manager /usr/local/sbin/ai-cli-manager
for p in rsync sha256sum tar gzip bash sh; do ln -s "/usr/bin/$p" "$r/bin/"; done
echo 'exit 0' >"$r/bin/update_cron"
cat >"$r/bin/curl" <<'CURL'
#!/bin/sh
while [ "$1" != "--output" ]; do shift; done
case "$3" in
  https://api.github.com/repos/earendil-works/pi/releases/*) agent=pi; version=1.10.0;;
  https://api.github.com/repos/anomalyco/opencode/releases/*) agent=opencode; version=2.5.1;;
  https://github.com/*) cp "/archives/${3##*/}" "$2"; exit;;
  *) exit 1;;
esac
file=$agent-linux-x64.tar.gz
digest=$(sha256sum "/archives/$file" | cut -d' ' -f1)
printf '{"tag_name":"v%s","draft":false,"prerelease":false,"assets":[{"name":"%s","digest":"sha256:%s"}]}' "$version" "$file" "$digest" > "$2"
CURL
chmod 700 "$r/bin/"{curl,update_cron}
cp /proc/meminfo "$r/proc"
for program in logger notify; do ln -s /bin/true "$r/bin/$program"; done
run_job() {
  job=$(/manager "$@" | jq -er '.job_identifier // .jobs[0].receipt.job_identifier')
  for attempt in {1..500}; do
    report=$(/manager __internal job --identifier "$job")
    case $(jq -r .state <<<"$report") in
      succeeded) return;;
      failed|cancelled) echo "$report"; exit 1;;
    esac
    sleep .1
  done
  echo "$report"
  exit 1
}
for tool in pi opencode; do
  run_job __internal initialize --tool "$tool"
  "$r/root/.local/bin/$tool" --version
  /manager status --tool "$tool" --json | jq -e --arg t "$tool" '.tools[$t].operational'
done
export HC_SOCKET=/tmp/lab.sock TERM=xterm-256color
export PATH="$r/root/.local/bin:$PATH"
mkdir /work
cd /work
opencode session list >/dev/null
oc_id=ses_1234567890abcdefghijklmnop
pi_id=12345678-1234-4123-8123-123456789abc
python3 - "$r/root/.opencode-managed/data/opencode/opencode.db" "$oc_id" <<'PYTHON'
import sqlite3, sys
db = sqlite3.connect(sys.argv[1], uri=False)
db.execute("insert into session_v2(id,project_id,slug,directory,title,version,time_created,time_updated) select ?,id,'testing','/work','Offline test','2.5.1',10000,10000 from project limit 1", (sys.argv[2],))
db.execute("insert into account values ('fixture','lab@example.test','https://example.test','dummy-access','dummy-refresh',1,1,1)")
db.commit()
PYTHON
file="$r/root/.pi/agent/sessions/--work--/2026-12-13T12-00-00-000Z_$pi_id.jsonl"
mkdir -p "$(dirname "$file")"
printf '{"type":"session","version":3,"id":"%s","timestamp":"2026-12-13T12:00:00Z","cwd":"/work"}\n' "$pi_id" >"$file"
open_agents() {
  /hc run --bg --name opencode --cwd /work -- /usr/bin/env AI_CLI_MANAGER_TEST_ROOT="$r" "$r/root/.local/bin/opencode" --session "$oc_id"
  /hc run --bg --name pi --cwd /work -- /usr/bin/env AI_CLI_MANAGER_TEST_ROOT="$r" "$r/root/.local/bin/pi" --session "$file"
  for tool in pi opencode; do
    id=$pi_id
    if test "$tool" = opencode; then id=$oc_id; fi
    for attempt in {1..60}; do
      report=$(/manager sessions --tool "$tool")
      if jq -e --arg id "$id" '.sessions | length==1 and .[0].state=="running" and .[0].session_id==$id and .[0].cwd=="/work"' <<<"$report" >/dev/null; then echo "$report"; break; fi
      sleep .15
    done
    jq -e --arg id "$id" '.sessions | length==1 and .[0].state=="running" and .[0].session_id==$id and .[0].cwd=="/work"' <<<"$report" >/dev/null
  done
}
open_agents
settings="$r/boot/config/plugins/ai-cli-manager/settings.json"
jq ".opencode.encrypt_credentials = true" "$settings" >"$settings.new"
mv "$settings.new" "$settings"
head -c 32 /dev/urandom >"$r/run/ai-cli-manager/credentials.key"
for tool in pi opencode; do run_job backup --tool "$tool"; done
current="$r/mnt/user/appdata/opencode/current"
test -s "$current/credential.aes"
test ! -e "$current/root/.opencode-managed/data/opencode/opencode.db"
/hc server stop
mv "$r/bin/curl" "$r/offline"
mv "$r/root" "$r/old-home"
mkdir "$r/root"
printf '%s\n' '{"valid_for":[]}' >"$r/mnt/user/appdata/opencode/authentication.json"
for tool in pi opencode; do run_job restore --tool "$tool"; done
# Simulate interruption after copying the sanitized database but before publishing the marker.
mv "$r/root/.opencode-persist-restored" "$r/held-marker"
jq '{generation_identifier, interrupted_restore: true}' "$current/manifest.json" >"$r/run/ai-cli-manager/restore-opencode.json"
run_job restore --tool opencode
test -e "$r/root/.opencode-persist-restored"
python3 - "$r/root/.opencode-managed/data/opencode/opencode.db" "$oc_id" <<'PYTHON'
import sqlite3, sys
db = sqlite3.connect("file:" + sys.argv[1] + "?mode=ro", uri=True)
assert db.execute("select access_token,refresh_token,token_expiry from account where id='fixture'").fetchone() == ("","",0)
assert db.execute("select directory from session_v2 where id=?", (sys.argv[2],)).fetchone() == ("/work",)
PYTHON
open_agents
/hc server stop
/manager __internal uninstall
unlink /usr/local/sbin/ai-cli-manager
test ! -e "$r/root/.pi/agent/extensions/ai-cli-manager.ts"
test ! -e "$r/root/.opencode-managed/config/opencode/plugins/ai-cli-manager/tui.ts"
test "$(pi --version)" = 1.10.0
test "$(opencode --version)" = "opencode v2.5.1"
SCENARIO
