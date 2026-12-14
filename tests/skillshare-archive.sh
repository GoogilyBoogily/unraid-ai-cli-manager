#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
cargo build --locked --features test-support
# Cargo can replace the bind mount source while a worker resolves /proc/self/exe.
cp "${CARGO_TARGET_DIR:-target}/debug/ai-cli-manager" "$lab/manager"
timeout 90 bwrap --unshare-all --uid 0 --gid 0 --die-with-parent --new-session \
  --clearenv --setenv HOME /root --setenv PATH /usr/bin:/bin \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
  --symlink usr/bin /bin --dev /dev --proc /proc --tmpfs /tmp --dir /root --chdir /root \
  --ro-bind "${SKILLSHARE_ARCHIVE:?official release tarball}" /release.tgz \
  --ro-bind "$lab/manager" /manager \
  --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group /bin/bash -seu <<'LAB'
umask 077
r=/tmp/fixture
export AI_CLI_MANAGER_TEST_ROOT=$r
src=$r/mnt/user/appdata/incoming
mkdir -p "$r"/{root/.claude,root/.local/bin,root/.local/share/claude/versions,bin,proc,boot/config/plugins/ai-cli-manager} "$src/skills/demo"
echo ai-cli-manager-fixture-v1 >"$r/.ai-cli-manager-fixture"
touch "$r/.storage-mounted" "$r/root/.claude-persist-restored"
cp /proc/meminfo "$r/proc"
for p in rsync sha256sum tar gzip bash sh; do ln -s "/usr/bin/$p" "$r/bin/"; done
ln -s /bin/true "$r/bin/notify"
printf '#!/bin/sh\necho "1.0.0 (Claude Code)"\n' >"$r/root/.local/share/claude/versions/1.0.0"
chmod 700 "$r/root/.local/share/claude/versions/1.0.0"
ln -s ../share/claude/versions/1.0.0 "$r/root/.local/bin/claude"
echo '{"backup_interval_minutes":15,"codex":{"enabled":false,"initialized":false,"automatic_updates":true},"claude":{"initialized":true,"enabled":true,"automatic_updates":true}}' >"$r/boot/config/plugins/ai-cli-manager/settings.json"
cat >"$r/bin/curl" <<'CURL'
#!/bin/sh
while [ "$1" != "--output" ]; do shift; done
test "$3" = https://github.com/runkids/skillshare/releases/download/v0.38.6/skillshare_0.38.6_linux_amd64.tar.gz || exit 1
cp /release.tgz "$2"
CURL
chmod 700 "$r/bin/curl"
echo lab >"$src/source-id"
printf -- '---\nname: demo\ndescription: example\n---\nAlpha\n' >"$src/skills/demo/SKILL.md"
worker() { /manager __internal skillshare-worker; }
worker <<<'{"action":"install","confirm":true,"tool":"claude"}'
mv "$r/bin/curl" "$r/offline"
worker <<<'{"action":"trust","confirm":true,"tool":"claude","source":{"path":"/mnt/user/appdata/incoming","identity":"lab","strict":false}}'
cmp "$src/skills/demo/SKILL.md" "$r/root/.claude/skills/demo/SKILL.md"
mv "$r/root" "$r/old-home"
mkdir "$r/root"
mv "$src" "$r/unavailable"
job=$(/manager restore --tool claude | jq -er '.jobs[0].receipt.job_identifier')
for i in {1..100}; do
  result=$(/manager __internal job --identifier "$job")
  if jq -e '.state=="succeeded"' <<<"$result" >/dev/null; then break; fi
  sleep .1
done
jq -e '.state=="succeeded"' <<<"$result"
cmp "$r/unavailable/skills/demo/SKILL.md" "$r/root/.claude/skills/demo/SKILL.md"
mv "$r/unavailable" "$src"
echo Beta >>"$src/skills/demo/SKILL.md"
worker <<<'{"action":"sync","confirm":true,"tool":"claude"}'
cmp "$src/skills/demo/SKILL.md" "$r/root/.claude/skills/demo/SKILL.md"
worker <<<'{"action":"rollback","confirm":true,"tool":"claude"}'
cmp "$r/old-home/.claude/skills/demo/SKILL.md" "$r/root/.claude/skills/demo/SKILL.md"
LAB
