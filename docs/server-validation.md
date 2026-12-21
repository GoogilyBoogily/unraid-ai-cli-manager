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

Start on BadDong after source review. Use the reviewed [Development bundle](distribution.md). Record the source commit and SHA256SUMS digest independently. Copy only the five verified assets into a private RAM directory. Compare the checksums with the trusted build record before running anything as root. Keep the flash drive, UserScripts, CLI homes and array unchanged for this step.

From the directory containing those files, run the following in a root shell. Use the exact archive name recorded for this build.

```bash
(
  set -eu
  umask 077
  printf '%s  SHA256SUMS\n' "$DIGEST" | sha256sum --check -
  sha256sum --check SHA256SUMS
  work=$(mktemp -d /tmp/ai-cli-preflight.XXXXXXXX)
  tar -xJf ai-cli-manager-0.9.0-x86_64-1.txz -C "$work" ./usr/local/sbin/ai-cli-manager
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

Test the official vendor release and its unattended update controls independently on a disposable Unraid setup first. Record the tested version and the observed update behavior.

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

## Promote the tested package

Review each agent’s upstream settings and verify current vendor controls. The old approved-version catalog was retired in 0.2.0. A working download does not prove that native unattended updates are suppressed.

Complete the [distribution checklist](distribution.md) before changing either manifest. Record the BadDong Beta pilot and the separate DongDaDong Stable result. Both are pending.

1. Add plugin listing XML and root `ca_profile.xml` with real project/support links. Follow the current [Community Applications submission requirements](https://ca.unraid.net/submit/help) and [repository XML contract](https://ca.unraid.net/submit/help/repository-xml).
2. Run Community Applications Validate, then Scan, and submit for manual review. Record the results. Don't advertise support beyond versions actually tested.

### Dashboard and diagnostic checks

- Compare both tools in the dashboard with JSON status during restore, loss of storage, pending restart and shutdown. Check external authentication manually. Verify admission closes during shutdown.
- Send a test notification. Repeat a disposable save failure twice, run an unrelated job and recover. Check severity, duplicate suppression, category controls and optional recovery delivery.
- Enable rotating logs on disposable storage. Check limits, privacy, mount loss, shutdown drain and RAM-only behavior after disabling logs.

### Session observations

Use disposable sessions for each CLI. Verify SessionStart, Stop and SessionEnd delivery. In a new Codex session, check `/hooks` for exactly one managed signal per event and verify unrelated user hooks retain their original trust. Compare the session ID, original working directory and running process with the private session list. Check concurrent sessions, normal exits, ambiguous ends, interrupted sessions, offline cold boot, missing projects and repeated array starts. Check that viewing Sessions starts no agent. Explicitly start a disposable native session and confirm Herdr ownership before using Stop. Manually verify the copied resume command opens the same session at an idle prompt. Keep IDs, directories and transcripts out of shared reports.

## 0.1.6 adapter verification

On 2026-12-13 the operator compared [abf1e5d](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/commit/abf1e5dcce4fbf4ccfc07cbc02608c18c6ca0c96) with the installed 0.1.5 on BadDong (Unraid 7.4.1 x86_64). The desktop suite passed 151 test executions and the isolated Herdr lab passed. [GitHub Actions](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49144719871) produced archive SHA256 `c39809ebafef8147ed5b2e223af70fd2f619d7ac7148cf3eadbd2c568c0d6f3c` and manifest SHA256 `193ca891e3a4a6b4cce547e7c13480ed990a1bdd27ae42ef14c79b688f8a6ce6`.

The operator ran only preflight and status from the CI binary in temporary storage. Preflight passed. Both versions agreed on schema, settings, readiness, authentication status, recovery, session admission, hook health, versions, errors and policy. The new capability flags distinguished Codex daemon detection from Claude side-by-side activation. CLI process identities and settings and schedule checksums stayed unchanged. Installed cron matched the manager schedule. The operator removed the temporary files. BadDong still runs 0.1.5. Installation, UI rendering and lifecycle checks for 0.1.6 remain untested on Unraid.

Both builds reported Claude ready and Codex needing attention. Codex had changed from 0.174.0 to 0.177.4 since the earlier trial. The standalone auto-update selector matched the current release instead of being empty. Both entries had modification times of 09:27 CST, before this comparison. The daemon preference and CLI startup and in-app checks remained disabled. The cause of the version change is unknown. Review the selection and update history before changing policy. The comparison did not restart any agents.

## 0.9.0 Development hot upgrade

On 2026-12-16 the supervised BadDong pilot upgraded from 0.1.5 to [db19940](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/commit/db199402b740b48b932240a8c8d4e05911d838cc) through Plugin Manager on Unraid 7.4.1 x86_64. [Development run 49822111103](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49822111103) built the private draft. The downloaded SHA256SUMS digest matched the build log.

| Item | SHA256 |
| --- | --- |
| SHA256SUMS | `8d1141d0fdf18514431c3fc772b5aebeedad91ad79b1ab556c374c12a63bf8db` |
| Package | `995cf1fedb11509d5c37839cb0626499e6fd5f6b390fdbc60ed98c9186c555f9` |
| Installed manifest | `f48ad48a2e66666f159038c6f427d30061e09331898e9f276639d28e8760785c` |

Both binaries passed individual preflight for Claude Code 2.1.332 and Codex 0.177.4. OpenCode, Pi and Herdr stayed disabled. The installed binary, cached package and registered manifest matched the draft. The CLI and daemon process IDs and start times stayed unchanged. One Codex conversation remained running. The monitor watched both agents. Cron matched the watchdog and two save jobs. Both update schedules paused pending upstream review.

The Codex selector warning cleared in a private mount namespace with only an empty standalone selector substituted. Initialize reapplied the policy on the adopted Codex installation. Other policy file hashes, migration journals and UserScripts schedule hashes stayed unchanged. Both agents saved format 4. A subsequent Codex save retained the empty selector. Claude reported ready. Codex reported restart required with no errors. The old CLI, helper and daemon remained running.

Each private appdata root retains a verified `.rollback-0.1.5.*` copy of the two pre-upgrade format 3 generations, their packages and prior manager configuration. Preserve later state separately before any rollback. The old binary cannot load format 4.

Independent Claude Opus 5.5 review passed the hot upgrade. The selector writer remains unknown. Recheck after 24 hours and after normal process restarts. Web UI rendering, live vendor suppression, reboot recovery, array lifecycle, rollback and public release remain open. No array events were triggered.

## BadDong daemon restart on 2026-12-17

At 13:19 CST, 28 hours and 32 minutes after the Codex repair, both update selectors were still empty with unchanged modification times. The daemon preference was off. The cached manager package matched the 0.9.0 digest above. Both tracked Codex sessions had ended. No interactive agents were running.

The plain JSON probe through `codex app-server proxy` timed out. A WebSocket query over the private Unix control socket returned an empty `thread/loaded/list` immediately before the restart. The old daemon had no children. Its outbound connection showed no traffic for 50 seconds. At 13:21 CST, `codex app-server daemon restart` replaced the process. The CLI, managed package and running daemon all reported 0.177.4. The new daemon had no loaded threads. Both sessions stayed ended. The selectors stayed empty and the preference stayed off. Claude Code and Codex both accepted sessions. The policy restart warning cleared.

This checks the daemon restart only. Interactive startup and request-level update suppression still need verification. Herdr stayed disabled on BadDong. The isolated desktop test in `tests/herdr-core.sh` passed with the pinned Core 0.1.23 archive and a fixture agent. No live array events ran.

## BadDong 0.9.2 Development pilot

On 2026-12-17, BadDong upgraded from 0.9.0 directly to [0.9.2](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/commit/b5522c66a9ee6a6d111da839bbee8a716ef3cebc) through Plugin Manager on Unraid 7.4.1. The 0.9.1 desktop reproduction failed to execute Core on a non-executable `/run`. The 0.9.2 isolated test passed with that mount policy and verified offline restoration after removing the RAM binary.

The private [Development run](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/50142067755) verified a clean rebuild. The downloaded SHA256SUMS digest matched the log at `5227b3b9d26bf5872158187270ca84bc55ef3c79fa4c60e2437c5143dc88a3a5`. The installed package, manifest, executable and dashboard files matched the draft. The [main desktop check](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/50142069783) initially returned null for the Codex approved versions list in `legacy_automatic_updates_wait_for_review_and_keep_saving`. The same commit passed 30 focused local runs and the full CI rerun. Investigate the intermittent failure before promotion.

Claude Code 2.1.332 and Codex 0.177.4 passed individual preflight and accepted sessions. Combined preflight reported missing packages only for disabled OpenCode and Pi. The daemon identity, launcher targets, executable hashes, tracked sessions, schedules and migration journals stayed unchanged. The existing Codex executable owner was UID 1001 behind a root-only home. Review ownership separately.

Only `herdr_enabled` changed in manager settings. All four agents required recovery consent before and after activation. Core 0.1.23 ran from private RAM with the pinned executable digest. Separate SSH connector requests reached the same process and reported zero live terminals. No Core network listener appeared. The root-only socket and saved identity matched the running service. The host reported no local Tailscale interface. Independent Claude Opus 5.5 review passed.

The 0.9.0 package remains on flash. The private `.rollback-0.9.0.*` directory in Claude appdata holds its manifest, settings, schedule and prior launcher directory mode. Before rollback, close managed terminals and disable Core. Restore the recorded mode of `/root/.local/bin` (0755 before activation, 0700 afterward) after verifying ownership and contents. Keep `/root` private.

Desktop and phone connections, live conversation recovery, array lifecycle, cold boot and rollback remain unverified. No array events ran.

## BadDong 0.9.3 conversation pilot

On 2026-12-20, the installed [0.9.3 Development build](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/50669912133) accepted persistent SSH connections from Forseti and Mimir. The operator also confirmed iPhone connectivity. Automatic recovery remained off.

**Dashboard launch remains blocked.** Both agents reported ready and accepting sessions. The session API rejected Create for both disposable directories with `session_not_ready`. The permission checks exclude Claude’s `auto` mode and Codex’s `danger-full-access` mode. Native commands in the managed Core used Claude plan mode and Codex read-only mode for this trial. No global permission changes were needed. Codex warned that Bubblewrap was missing from PATH. Neither prompt required tools.

**Codex native resume passed.** Two read-only viewer attachments detached successfully. The original terminal exited cleanly. A fresh terminal resumed the exact ID in the original directory and returned idle. Both desktops saw the replacement terminal. Live and committed transcripts each contained one task start, one completion, one user marker and one assistant marker, with no function calls. This checks RAM state and the saved copy. No cold restore ran.

**Manager tracking failed after resume.** The index retained the daemon’s process identity and an ended state while Core showed a live, idle CLI. The resumed ID and directory matched. No recovery instance was assigned. Treat the session list as unreliable for this case until the manager can verify daemon-backed sessions against their actual terminals.

**Claude authentication blocked the first turn.** The manager detected a credential file. The CLI reported a login timeout and its authentication status returned signed out. A saved error transcript does not establish successful conversation recovery.

**Claude native resume passed after sign-in.** The CLI confirmed authentication and the saved credential file matched the live file on BadDong. A fresh text-only turn returned the exact marker. The live and committed transcripts matched on session ID, directory and marker counts. The terminal exited cleanly. A new process resumed that ID in plan mode in the original directory and displayed the marker at an idle prompt with zero new turns. Both desktops showed one live terminal per pilot. The manager reported Claude running without a recovery instance. This verifies native manual resume from RAM. Dashboard recovery and cold restore remain unverified.

## BadDong 0.9.5 manager recovery pilot

On 2026-12-20, BadDong ran 0.9.5 with Herdr Core 0.1.23 and automatic recovery off. The manager session API started both agents with restricted permissions in empty private test directories. Each agent answered one text-only marker prompt without tool calls. Both transcripts matched their committed generations.

**Claude passed manual manager recovery.** The first trust prompt defaulted to exit. After confirming the disposable folder on a fresh launch, the manager tracked an active, restricted instance. A graceful exit recorded a closed session. Manager Resume reopened the exact ID in the same directory in plan mode, with the original marker visible and zero new turns. The manager recognized the replacement instance. The final exit returned the record to closed.

**Codex 0.177.4 remains blocked.** The shared daemon reported the conversation without a confirmed terminal owner. The manager refused Resume with `recovery_review`. A separate native Herdr test with `--no-daemon` identified a client owner after the first turn. Native exact-ID resume with that flag displayed the original marker at an idle prompt. The index still showed the previous ended record and the manager had no recovery instance. The saved transcript contained one turn. This flag alone does not establish a successful manager recovery. Two additional native resumes showed the same client holding the exact thread's writer lock and rollout file while idle. Neither added a turn.

All test terminals exited. No array events, reboot, automatic recovery or daemon restart ran. This trial exercised the backend directly. Browser interaction and recovery from cold storage still need separate validation.

## BadDong 0.10.0 upgrade ordering

BadDong 7.4.1 rejected 0.10.0 as older than 0.9.6. The supervised pilot used Plugin Manager’s forced option after verifying the version and package. Both the install and bulk update paths compare version strings with `strcmp`. The normal upgrade to 0.10.1 (`3180bef`) succeeded without forcing. Plugin Manager registered `0000.0010.0001`. Both agent preflights passed. The installed package matched SHA256 `861a7ec5819ea203441e99b23b209b50f96b84fb9a4ba660711e27c3036cd9d8`.

DongDaDong 7.4.1 installed the same package with all agents and Herdr disabled. Claude preflight matched the legacy installation. Both UserScripts schedule files, the Claude persistence script and its boot marker matched their pre-install checksums. No migration or array event ran.

## BadDong 0.9.6 managed Codex resume

BadDong upgraded through Plugin Manager to 0.9.6 (`2c3d170`). The registered manifest and installed binary matched the build. Both enabled agents passed preflight. OpenCode and Pi were disabled and had no installed packages.

One restricted Codex 0.177.4 session completed one marker turn with no tool calls. The saved transcript matched RAM. After Stop and Resume, one idle terminal showed the same marker in the original directory. The manager recognized the exact ID and active instance without new input. A second Stop left no live terminal. Both stops recorded closed intent while Sessions reported interrupted. The desktop fix checks the stopped instance before displaying closed.

Automatic recovery stayed off. No reboot or array event ran.
