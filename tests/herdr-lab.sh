#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --example herdr_lab
core=$(readlink -f "$(command -v hc)")
timeout 45 bwrap --unshare-all --uid 0 --gid 0 --die-with-parent --new-session \
  --clearenv --setenv HOME /root --setenv SHELL /bin/bash --setenv PATH /usr/bin:/bin \
  --setenv HC_SESSION ai-manager-lab --ro-bind /usr /usr --symlink usr/lib /lib \
  --symlink usr/lib64 /lib64 --symlink usr/bin /bin --dev /dev --proc /proc \
  --tmpfs /tmp --dir /root --dir /state --dir /lab --dir /projects --chdir /root \
  --ro-bind "$core" /hc --ro-bind "${CARGO_TARGET_DIR:-target}/debug/examples/herdr_lab" /controller \
  --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group \
  /bin/bash -seu <<'SCENARIO'
set -o pipefail
umask 077
echo synthetic-only >/lab/sentinel
cat >/lab/claude <<'AGENT'
#!/bin/bash
set -eu
test "$#" -eq 2
printf '%s|%s|%s|%s\n' "$0" "$1" "$2" "$PWD" >> /state/launches
echo "idle"
if read -r input; then touch /state/replayed; fi
AGENT
chmod 700 /lab/claude
cp /lab/claude /lab/codex
project="/projects/one workspace"
mkdir -p "$project"
touch /state/launches
jq -n '{settings:{enabled:true,initialized:true},readiness:"ready",operational:true,operation:"idle",accepting_sessions:true,authentication:"file_present",conversation_recovery:"state_ready",native_update_policy:{configured:true},restart_required:false,session_warning:false,session_recovered:false,errors:[]} as $t | {schema_version:1,tools:{claude:$t,codex:$t}}' >/state/ready
jq -n --arg cwd "$project" '[{name:"lab-one",tool:"claude",session_id:"A1",cwd:$cwd,state:"active"},
{name:"lab-two",tool:"codex",session_id:"B2",cwd:$cwd,state:"active"},
{name:"lab-later",tool:"codex",session_id:"C3",cwd:"/projects/later",state:"active"},
{name:"lab-closed",tool:"claude",session_id:"D4",cwd:$cwd,state:"closed"},
{name:"lab-unknown",tool:"claude",session_id:"E5",cwd:$cwd,state:"claimed"}]' >/state/active.json
observe() {
  for tool in claude codex; do
    jq --arg tool "$tool" --arg state "$1" '[.[]|select(.tool==$tool)|{session_id,cwd,state:$state}]|{schema_version:1,tool:$tool,total:length,offset:0,sessions:.}' /state/active.json >"/state/$tool.json"
  done
}
check() {
  for i in {1..60};do
    if [ "$(wc -l </state/launches)" -eq "$1" ];then break;fi
    sleep .05
  done
  test "$(wc -l </state/launches)" -eq "$1"
  /hc ls --all --json|jq -e --argjson count "$2" '[.terminals[]|select(.state=="live")]|length==$count' >/dev/null
  test ! -e /state/replayed
}
observe interrupted
/controller recover
test ! -s /state/launches
touch /state/storage-ready
jq '.tools.codex.restart_required=true' /state/ready >/state/status.json
/controller recover
check 1 1
cp /state/ready /state/status.json
/controller recover
/controller recover
check 2 2
cp /state/active.json /state/original
jq '.[0].session_id="different"' /state/original >/state/active.json
if /controller recover 2>/state/conflict; then exit 1; fi
grep -q 'terminal identity conflict' /state/conflict
mv /state/original /state/active.json
check 2 2
grep -Fx "/lab/claude|--resume|A1|$project" /state/launches
grep -Fx "/lab/codex|resume|B2|$project" /state/launches
ln -s "$project" /projects/later
/controller recover
check 2 2
unlink /projects/later
mkdir /projects/later
/controller recover
check 3 3
/hc kill lab-two >/dev/null
observe running
/controller capture
/hc server stop >/dev/null
observe interrupted
/controller recover
/controller recover
check 5 2
test "$(grep -Fc '|A1|' /state/launches)" -eq 2
test "$(grep -Fc '|B2|' /state/launches)" -eq 1
test "$(grep -Fxc '/lab/codex|resume|C3|/projects/later' /state/launches)" -eq 2
jq -e '.[1].state=="closed" and .[3].state=="closed" and .[4].state=="claimed"' /state/active.json >/dev/null
/hc server stop >/dev/null
/controller recover
check 7 2
/hc server stop >/dev/null
jq '.[0].session_id="--version"' /state/active.json >/state/invalid
mv /state/invalid /state/active.json
if /controller recover 2>/dev/null;then exit 1;fi
test "$(wc -l </state/launches)" -eq 7
echo "Herdr isolated recovery passed"
SCENARIO
