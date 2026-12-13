# Server validation and release gates

**Pilot in progress.** On 2026-12-12 a supervised Unraid 7.4.1 x86_64 pilot installed 0.1.0 from `6c8cffc` with both tools disabled. Startup exposed a non-executable script header in Unraid's cron helper. Version 0.1.1 from `4c8d5f4` (archive SHA256 `d2bee4b64e7610bfc8b7d98a0b9726544e8685a048e73c85d4e776a7cf656b93`) fixed registration before takeover.

Claude Code 2.1.332 and Codex 0.174.0 were adopted separately. The running Codex processes remained in place. Each tool published a second generation. Both schedule copies matched the expected changes and the installed cron contained only the manager jobs for these tools. The monitor then picked up its own SQLite activity. Check that an idle Codex save settles after upgrading to 0.1.2. No array events were triggered. Reserve disruptive tests for an isolated test system.

Record commit, package SHA256, Unraid version, tool versions, date, operator, result, and secret-free evidence for every gate. The intended first host is Unraid 7.3.4 x86_64. Don't infer support from a desktop Linux pass.

## Read-only preflight

Start on BadDong after source review. Use a reviewed commit and build it with `packaging/verify.sh`. Record the commit and both SHA256 values independently. Copy only the three files from `dist/` into a private RAM directory. Compare the checksums with the trusted build record before running anything as root. Keep the flash drive, UserScripts, CLI homes and array unchanged for this step.

From the directory containing those files, run the following in a root shell. Use the exact archive name recorded for this build.

```bash
(
  set -eu
  umask 077
  sha256sum --check SHA256SUMS
  work=$(mktemp -d /tmp/ai-cli-preflight.XXXXXXXX)
  tar -xJf ai-cli-manager-0.1.3-x86_64-1.txz -C "$work" ./usr/local/sbin/ai-cli-manager
  "$work/usr/local/sbin/ai-cli-manager" preflight --tool all --json
)
```

The extracted program checks an existing installation for adoption. It reads live package and configuration metadata, scans file sizes, checks mounted storage and estimates space for a full save plus 64 MiB. It checks the legacy scripts, wrappers, schedules, cron, boot markers and active processes. It never launches the agents or creates manager state. Allow time for a large directory tree.

- Exit 0 requires `checks_passed: true`. A failed check exits 1. Inspect `missing_programs` and each tool's `error_code` on stdout. Host or settings errors appear on stderr. Repeat with `--tool claude` or `--tool codex` for independent adoption.
- `missing_legacy_utilities` lists optional external tools. Resolve missing utilities needed by the old scripts before relying on legacy rollback.
- A pass describes one point in time. No locks or space are reserved. Adoption validates its inputs again. Preflight cannot prove database integrity, write access, usable authentication or real session recovery.
- A missing marker, unexpected script, conflicting schedule or partial migration requires investigation. Preserve all copies. Never manufacture markers or relax source matching to make a check pass.

## Supervised pilot

Obtain explicit approval for installation and migration. With the array up, confirm the local Plugin Manager supports cached archives as described in [upstream contracts](upstream-contracts.md). The preview has no published download. Stage the verified archive under the exact `FILE Name` in the manifest. Stop if a different archive already occupies that path. Confirm the staged hash again. Use the local reviewed `ai-cli-manager.plg` through Plugin Manager. Never bypass the manifest by running `upgradepkg` directly.

Verify the newly installed plugin remains inert on a host without settings. Follow [migration](migration.md) one tool at a time. Retain all legacy files. Confirm both schedule copies and the live crontab after each adoption. Inspect `/run/ai-cli-manager/start.json` and `start-errors.json` for restore receipts and cron or monitor failures. Verify a new state save before any separately approved array stop or reboot.

Test the official vendor release and its unattended update controls independently on a disposable Unraid setup first. Only then review a catalog entry for that version, rebuild and test managed installation and updates. Leave the catalog empty for any unverified tool. Keep Herdr deployment and automatic conversation resumption out of this pilot until the manager passes the gates below.

## Evidence checklist

| Gate | Required evidence | Result |
| --- | --- | --- |
| Cold boot | Mount guard never creates `/mnt/user` on rootfs, committed state and helpers restore offline, boot markers appear only after success | Pending |
| Hot installation | New installation stays inert, existing settings survive reinstall, cron activates after Plugin Manager registration | Partial, initial install and upgrade verified. Reinstall pending |
| Independent migration | Claude then Codex adoption with live sessions, both schedule copies and generated cron, unrelated jobs preserved | Passed with active Codex and idle Claude. Active Claude pending |
| Migration rollback | Interrupted phases and changed owned/unrelated schedule entries, recoverable journal and before-images | Pending |
| Stop/start | Repeated array stop/start, admission closes, workers and descendants exit, final backup stays within 120 seconds | Pending |
| Capacity and timing | Representative 1.2 GB+ Codex state, elapsed backup time, free space, peak RAM, full-copy reserve and disk-full failure | Pending |
| Codex execution | Reproduce initramfs `pivot_root: Invalid argument`, verify explicit fresh-install opt-in, preserve on-request approvals | Pending |
| Claude update policy | DISABLE_AUTOUPDATER suppresses unattended paths, manual `claude update` remains usable, active process restart status | Pending |
| Codex update policy — release blocker | Automatic updates OFF across CLI startup, in-app update paths, installer selection metadata, and an already-running daemon. Test daemon separately and after restart. Observe network/update attempts and package selections | Pending |
| Monitor and hooks | Verify nested file events, actual Stop and SessionEnd delivery, trust prompts, intentional logout, recovery after missing storage and shutdown during a save | Pending |
| Version switch | Verify a live Claude session keeps its executable, the Codex launcher and helper follow the same selector, a deferred request rechecks its target and disabling automatic updates cancels it | Pending |
| Managed updates | Approved pinned target, identical version skip, unknown/manual newer version retained, installer failure rollback, install success with persistence failure | Pending |
| Running daemon | Report its actual version separately, never automatically replace/restart it, accurate pending restart state | Pending |
| Web security | Native authentication and CSRF with real Unraid PHP prepend/nginx, malformed requests rejected before backend actions | Pending |
| Upgrade/uninstall | Upgrade drains work, uninstall preserves settings/state/installations, reinstall and explicit legacy export rollback work | Pending |
| Notifications | One native warning for repeated failure, success resets deduplication, no secrets in logs/status | Pending |

## Approve a vendor target

Only after the matching tests pass, put the exact stable numeric version and `server_verified: true` into `packaging/approved-versions.json` for that tool. Recheck official installer/configuration interfaces and retain vendor integrity checks. Run all desktop checks again and review the catalog/evidence change. A version number alone isn't update-policy evidence.

The catalog accepts a primary entry per tool and optional `additional_claude` and `additional_codex` arrays of entries. Use `latest_stable: true` for the stable channel. Confirm the version, verification evidence and channel before publishing the manager. Both channels require server verification.

The current empty catalog intentionally blocks fresh installs and managed updates. Existing supported package layouts can still be adopted and persisted for supervised tests. Don't flip the verification flag to make the UI green.

## Publish a beta

1. Complete the required gates and independent code review. Make server evidence reviewable without uploading private CLI state.
2. Run the draft release workflow on the reviewed commit. Inspect the static `.txz`, package SHA256, manifest compatibility bounds, changelog, and URLs.
3. Publish a beta only after review. Copy its generated manifest to root `ai-cli-manager.plg` on the release branch so the raw install/update URL exists and references the immutable release asset.
4. Add plugin listing XML and root `ca_profile.xml` with real project/support links. Follow the current [Community Applications submission requirements](https://ca.unraid.net/submit/help) and [repository XML contract](https://ca.unraid.net/submit/help/repository-xml).
5. Run Community Applications Validate, then Scan, and submit for manual review. Record the results. Don't advertise support beyond versions actually tested.

### Dashboard and diagnostic checks

- Compare both tools in the dashboard with JSON status during restore, loss of storage, pending restart and shutdown. Check external authentication manually. Verify admission closes during shutdown.
- Send a test notification. Repeat a disposable save failure twice, run an unrelated job and recover. Check severity, duplicate suppression, category controls and optional recovery delivery.
- Enable rotating logs on disposable storage. Check limits, privacy, mount loss, shutdown drain and RAM-only behavior after disabling logs.

### Session observations

Use disposable sessions for each CLI. Verify SessionStart, Stop and SessionEnd delivery and inspect Codex hook trust. Compare the session ID, original working directory and running process with the private session list. Check concurrent sessions, normal exits, ambiguous ends, interrupted sessions, offline cold boot, missing projects and repeated array starts. Check that the dashboard never starts a process. Manually verify the copied resume command opens the same session at an idle prompt. Keep IDs, directories and transcripts out of shared reports.
