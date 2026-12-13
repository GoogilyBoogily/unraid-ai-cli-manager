# Server validation and release gates

**Pilot in progress.** On 2026-12-12 a supervised Unraid 7.4.1 x86_64 pilot installed 0.1.0 from `6c8cffc` with both tools disabled. Startup exposed a non-executable script header in Unraid's cron helper. Version 0.1.1 from `4c8d5f4` (archive SHA256 `d2bee4b64e7610bfc8b7d98a0b9726544e8685a048e73c85d4e776a7cf656b93`) fixed registration before takeover.

Claude Code 2.1.332 and Codex 0.174.0 were adopted separately. The running Codex processes remained in place. Each tool published a second generation. Both schedule copies matched the expected changes and the installed cron contained only the manager jobs for these tools. The monitor then picked up its own SQLite activity. Idle saves settled on 0.1.4. No array events were triggered. Reserve disruptive tests for an isolated test system.

Record commit, package SHA256, Unraid version, tool versions, date, operator, result, and secret-free evidence for every gate. The intended first host is Unraid 7.3.4 x86_64. Don't infer support from a desktop Linux pass.

## 0.1.4 pilot and 0.1.5 catalog evidence

On 2026-12-12 the operator used a supervised SSH session on BadDong (Unraid 7.4.1 x86_64). The 0.1.4 working tree was based on `b878249`. Its archive SHA256 was `0c9c165695c42f1f46c55c7f585ab1f168baca161e8be12f1ba2a0827ed07fe0` and its manifest SHA256 was `1014cfaf78529e78702fd863f536dbedfb644d3005beec5287436cc5c44f367f`. The live upgrade from 0.1.3 kept the empty catalog. After confirming both adoptions were committed, reapplying Codex policy wrote the daemon preference in RAM and the selected generation. Existing CLI process identities, settings, hooks and schedules matched preflight. Both monitors settled with no pending work. Codex CLI 0.174.0 and daemon 0.177.4 still need a restart and Codex hook trust review. No array events or live vendor upgrades ran.

The operator tested both vendors in disposable fixture homes and repeated with a private candidate binary in mount and PID namespaces with RAM storage. The tests called the scheduled worker directly. They did not wait for wall-clock cron or use production accounts. Both [installer digests](upstream-contracts.md) matched. Native fresh install, disabled tick, manual update, equal-version skip, confirmed downgrade and enabled tick took about 40 seconds per tool. Installed and saved versions agreed. This measures empty homes on tmpfs, not production save performance.

- **Claude** passed for [stable](https://downloads.claude.ai/claude-code-releases/stable) 2.1.332 and [latest](https://downloads.claude.ai/claude-code-releases/latest) 2.1.346. Doctor reported disabled on both. A private offline proxy saw no downloads.claude.ai requests during either short interactive startup. Both manual commands attempted that host. With networking available, `claude update` succeeded and the manager retained the newer version against an older pin. Update Now worked with scheduling on and off. An active CLI deferred a scheduled switch. Turning deferral off allowed the switch with the original process still on its old executable and restart required.
- A modified installer failed before execution. A mismatched staged version left both selections at 2.1.332. Forced rsync failure after activation reported installation succeeded and persistence failed, with live 2.1.346 and saved 2.1.332. A subsequent save converged. Confirmed rollback restored both selections and two generations remained.
- **Codex remains blocked.** CLI 0.174.0 and 0.177.4 exposed disabled in-app updates. The isolated eligible 0.177.4 updater exited at its first 300-second check after disabling automatic updates. The daemon remained alive. Restart with the preference off spawned no updater. Manual daemon update attempted the installer. Signed-out CLI startup reached a welcome screen and contacted GitHub and ChatGPT hosts through a rejecting proxy. Hostnames cannot distinguish release requests from other traffic. Both [0.174.0](https://github.com/openai/codex/blob/rust-v0.174.0/codex-rs/tui/src/updates.rs) and [0.177.4](https://github.com/openai/codex/blob/rust-v0.177.4/codex-rs/tui/src/updates.rs) guard startup checks. Verify actual request paths with disposable signed-in sessions and a positive control before promotion. Never record headers, tokens or bodies.

The local 0.1.5 catalog enables only those Claude targets. Unraid 7.3.4 remains an untested compatibility floor. Retest there before public release.

### Local candidate build

The 2026-12-12 desktop build of 0.1.5 used uncommitted changes over `b878249` with `SOURCE_DATE_EPOCH=1797126084`. The sorted SHA256 manifest of tracked Cargo.toml, Cargo.lock, src, packaging and unraid files hashed to `26472e594e52399f287903dbddd5ba4a31bb70c13813f8792f3846eca719602f`. The archive SHA256 was `cb1ac1df0dcd45f27ddb26426b5e15565746a337e03e7bbe7ee6e36d2deee93d` and the plugin manifest SHA256 was `3bbd4b5d85d72564ca478514e298181dbc8e7921dabcba17dc920bbddd67d24a`. Desktop verification passed. This build was not deployed. Rebuild from a reviewed commit and record its new checksums before installing.

## BadDong 0.1.5 deployment and signed-in startup

On 2026-12-13 the operator deployed [33b099a](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/commit/33b099af77e65bffdda4be316691c739397ccb11) over SSH on Unraid 7.4.1 x86_64. The desktop build passed 145 test executions across configurations, packaging and lint checks. [CI passed](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49112464958). The locally built archive SHA256 was `c9f81c298e362f3cf8def3b8cb049e516b7abcc4d719d50fb97438baabb48e01` and the manifest SHA256 was `85edfb61e0979f7364f1ca8af57915acf90a088a24f5c0ded61a0ddc413ca9e0`.

The CI archive also passed its own checksum checks. It differed from the deployed build in archive permissions and the compiled manager binary. The remaining file contents matched. Use the recorded local checksums for this deployment.

Plugin Manager installed the cached package and reconciled cron. The live binary matched the archive. Preflight passed. The five installed jobs in `crontab -c /etc/cron.d -l` matched the generated schedule. Manager settings, legacy schedules, CLI configuration, hooks and existing CLI process identities matched preflight. Both monitors settled. Claude selected the installed 2.1.332. Codex still reported restart required and hooks awaiting trust. No array events, live CLI upgrades or daemon restarts ran.

The operator launched Codex 0.174.0 and 0.177.4 as interactive CLIs in separate mount and PID namespaces with temporary homes. Each used read-only local sign-in and package mounts. The 0.177.4 executable came from the daemon package. Both reported ChatGPT login. Only the startup check varied between runs. In-app updates and automatic daemon updates stayed off. Package selection stayed unchanged.

| Fresh home per version and condition | Startup check on | Startup check off |
| --- | --- | --- |
| Online, about 10 seconds per run | Both wrote a fresh version cache for 0.177.4 | Neither wrote a version cache |
| Separate offline network namespace, rejecting proxy | One api.github.com CONNECT per version | Zero api.github.com CONNECTs for either version |

This resolves the earlier signed-out ambiguity for the observed startup window. The proxy counted hosts only. It did not inspect HTTPS paths. The test covers startup behavior independently of the running daemon test above. Keep the shipped Codex catalog empty until candidate review covers the remaining managed update failure paths and fresh-install sandbox consent. Recheck the live daemon after a supervised restart. Public release and array lifecycle validation remain pending.

## Read-only preflight

Start on BadDong after source review. Use a reviewed commit and build it with `packaging/verify.sh`. Record the commit and both SHA256 values independently. Copy only the three files from `dist/` into a private RAM directory. Compare the checksums with the trusted build record before running anything as root. Keep the flash drive, UserScripts, CLI homes and array unchanged for this step.

From the directory containing those files, run the following in a root shell. Use the exact archive name recorded for this build.

```bash
(
  set -eu
  umask 077
  sha256sum --check SHA256SUMS
  work=$(mktemp -d /tmp/ai-cli-preflight.XXXXXXXX)
  tar -xJf ai-cli-manager-0.1.5-x86_64-1.txz -C "$work" ./usr/local/sbin/ai-cli-manager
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
| Claude update policy | DISABLE_AUTOUPDATER suppresses unattended paths, manual `claude update` remains usable, active process restart status | Passed in isolation on 7.4.1 |
| Codex update policy — release blocker | Automatic updates OFF across CLI startup, in-app update paths, installer selection metadata, and an already-running daemon. Test daemon separately and after restart. Observe network/update attempts and package selections | Signed-in startup passed (host counts and cache). Live restart pending |
| Monitor and hooks | Verify nested file events, actual Stop and SessionEnd delivery, trust prompts, intentional logout, recovery after missing storage and shutdown during a save | Pending |
| Version switch | Verify a live Claude session keeps its executable, the Codex launcher and helper follow the same selector, a deferred request rechecks its target and disabling automatic updates cancels it | Partial, see pilot evidence |
| Managed updates | Approved pinned target, identical version skip, unknown/manual newer version retained, installer failure rollback, install success with persistence failure | Claude passed in isolation. Codex pending |
| Running daemon | Report its actual version separately, never automatically replace/restart it, accurate pending restart state | Partial, live mismatch identified and daemon preserved |
| Web security | Native authentication and CSRF with real Unraid PHP prepend/nginx, malformed requests rejected before backend actions | Pending |
| Upgrade/uninstall | Upgrade drains work, uninstall preserves settings/state/installations, reinstall and explicit legacy export rollback work | Pending |
| Notifications | One native warning for repeated failure, success resets deduplication, no secrets in logs/status | Pending |

## Supervised updater validation

Use an isolated Unraid test system with disposable homes. Never add a release to the shipped catalog just to test it. For the first test use an isolated test-support fixture and its private test catalog. Repeat against a disposable native install with a private candidate build before reviewing promotion. Keep all candidate artifacts separate from published packages.

1. Compare both installer hashes to [the reviewed scripts](upstream-contracts.md). Review any drift, including the download sources and integrity checks. Verify that a changed script fails before execution.
2. Record the CLI and daemon versions and current selection, without credentials. Disable manager automatic updates. Check Claude Doctor, Codex startup, in-app features and installer selection markers. Start with an already running, update-eligible daemon and updater. Observe at least one full scheduled check and restart in isolation. Verify no unattended download or version change. Compare process identities, not PID file existence. Recheck on a new CLI session.
3. Exercise manual vendor commands separately. A user-requested daemon update may restart the daemon. Never run that test against a live session. Verify Update Now with manager scheduling both off and on, the 04:00 path, deferral, same version, explicit downgrade, failed validation, rollback and failed persistence. Compare launchers, bundled helpers and both recovery points.
4. Record the OS build, architecture, versions, script digests, result, duration and a redacted description of network observations here. A configured policy or a matching version alone cannot establish suppression.

## Approve a vendor target

Only after the matching tests pass, put the exact stable numeric version, the reviewed installer script’s lowercase 64-character `installer_sha256` and `server_verified: true` into `packaging/approved-versions.json` for that tool. Recheck official installer/configuration interfaces and retain vendor integrity checks. Run all desktop checks again and review the catalog/evidence change. A version number alone isn't update-policy evidence.

The catalog accepts a primary entry per tool and optional `additional_claude` and `additional_codex` arrays of entries. Use `latest_stable: true` for the stable channel. Confirm the version, verification evidence and channel before publishing the manager. Both channels require server verification.

The empty Codex entry blocks fresh Codex installs and managed Codex updates. Existing supported package layouts can still be adopted and persisted for supervised tests. Don't flip the verification flag to make the UI green.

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

## 0.1.6 adapter verification

On 2026-12-13 the operator compared [abf1e5d](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/commit/abf1e5dcce4fbf4ccfc07cbc02608c18c6ca0c96) with the installed 0.1.5 on BadDong (Unraid 7.4.1 x86_64). The desktop suite passed 151 test executions and the isolated Herdr lab passed. [GitHub Actions](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49144719871) produced archive SHA256 `c39809ebafef8147ed5b2e223af70fd2f619d7ac7148cf3eadbd2c568c0d6f3c` and manifest SHA256 `193ca891e3a4a6b4cce547e7c13480ed990a1bdd27ae42ef14c79b688f8a6ce6`.

The operator ran only preflight and status from the CI binary in temporary storage. Preflight passed. Both versions agreed on schema, settings, readiness, authentication status, recovery, session admission, hook health, versions, errors and policy. The new capability flags distinguished Codex daemon detection from Claude side-by-side activation. CLI process identities and settings and schedule checksums stayed unchanged. Installed cron matched the manager schedule. The operator removed the temporary files. BadDong still runs 0.1.5. Installation, UI rendering and lifecycle checks for 0.1.6 remain untested on Unraid.

Both builds reported Claude ready and Codex needing attention. Codex had changed from 0.174.0 to 0.177.4 since the earlier trial. The standalone auto-update selector matched the current release instead of being empty. Both entries had modification times of 09:27 CST, before this comparison. The daemon preference and CLI startup and in-app checks remained disabled. The cause of the version change is unknown. Review the selection and update history before changing policy. The comparison did not restart any agents.
