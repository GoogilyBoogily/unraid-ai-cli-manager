# Desktop validation

## 0.9.0 distribution checks

Run `packaging/verify.sh` and `packaging/reproduce.sh` from a clean checkout. The independent rebuild uses another source and target path with a restrictive umask. Promotion tests use disposable repositories and simulated GitHub responses. They do not authorize a release.

## 0.8.0 CI artifact

[CI](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49198556899) passed at `f22ea9058fcb83a115972bbb2e30d9687f76e462`. Package SHA256 `a98f7e0777c39799a06b1cbc4de1e46be9064362195580d556f5103d7b53d17b`. Manifest SHA256 `cbea966125d21050cf7f68209a71fe7a04f2385db4fab9492244a78465de4b5a`.

## 0.8.0 desktop dashboard and session controls

The isolated Core lab in `tests/herdr-core.sh` uses a synthetic agent to check session organization, external and stale stop refusals, confirmed stops, exact-ID resume after remapping and typed creation. The pinned Core rejected names longer than 32 characters. Generated names now fit that limit. Chromium checks used rendered PHP and mocked responses at 390 and 1440 pixels for the eight views, session controls, text escaping and Skillshare navigation.

On a disposable Unraid host, check both themes, disabled agents, authentication expiry, session ownership, actual idle prompts and notification delivery. Confirm that private project paths and session IDs stay out of alerts. Real agent recovery and lifecycle checks remain release gates.

## 0.7.0 CI artifact

[CI](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49196231078) passed at `91857a6cf554303f83c917491c0e616aa1c6dc8f`. Package SHA256 `3bdde48b3f6ddfce3383bb7ee3055c45a642e37b65a08c8f359d35543a6a90f9`. Manifest SHA256 `8d56455f5c90b8d3e779e2698299dee4ec68517625e43f36ddb5ba41ba077b1c`.

## 0.7.0 desktop Skillshare

Run `SKILLSHARE_ARCHIVE=/path/to/skillshare_0.38.6_linux_amd64.tar.gz bash tests/skillshare-archive.sh` with bubblewrap, jq and rsync. The network-isolated root lab serves the official archive from a fixture, installs the verified binary, imports a synthetic skill, restores offline with the source absent, updates through the cached CLI and rolls back. Rust fixtures cover strict approval, local edits, deletion, failed saves, isolation, source changes, worker admission and conflicting links. Chromium checks used rendered PHP and mocked responses at 390 and 1440 pixels.

Verify real share permissions, agent skill discovery, notifications, memory use, cron timing and array-stop drain during supervised Unraid validation.

## 0.6.0 CI artifact

[CI](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49191859683) passed at `e07e707293b4a4bca6a5b057dc3bbf0db4e9aa31`. Package SHA256 `bfed81d6500d8961399129103cad98435e5baa090234338716f5e3194c44aeb9`. Manifest SHA256 `f3803055e401c9271c80ef9ca470087f6e2287ac5bc7fc5f30357c7d2b39b9f1`.

## 0.6.0 desktop providers

Rust fixtures cover assignment isolation, keyless local endpoints, model-list filtering, CSRF, simulated native login and logout, credential replacement, failed saves and offline restore with the wrong and correct keys. The archive lab encrypts OpenCode's database and reopens synthetic conversations after offline restore. The Core lab uses disposable state.

Before rollout, verify HTTPS Settings requests, real vendor authorization, selected model and billing account, token refresh, logout, key provisioning order and OpenCode peak RAM on a disposable host. Check that provider and sign-in terminals never resume automatically. No real provider traffic or production lifecycle tests are part of the desktop suite.

## 0.5.0 CI artifact

[CI](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49188672505) passed at `088ca3b423b186b94d08637aa0afa649fe6d234c`. Package SHA256 `eba9dc1554d5d993f3336e1653bca94b9cb0ce51c9f6691323df59ed0ebabc76`. Manifest SHA256 `46b9ffcb99233b63785c5a7e7b9d20d97ffdf0143d5cb5212e1fd3072a879ecd`.

## 0.5.0 desktop agents

Run `AGENT_ARCHIVES=/path/to/archives bash tests/agent-archives.sh` on Linux with bubblewrap, jq, Python SQLite, rsync and hc on PATH. Supply the original [OpenCode archive](https://github.com/anomalyco/opencode/releases/tag/v2.5.1) and [Pi archive](https://github.com/earendil-works/pi/releases/tag/v1.10.0) named `opencode-linux-x64.tar.gz` and `pi-linux-x64.tar.gz`. Both archive digests are pinned in `src/operations/upstream.rs`. Other versions require the official GitHub release asset digest. This provides no independent publisher signature.

The isolated root lab used fixed release responses and real packages. It installed both, opened synthetic sessions through Core, checked the exact IDs and working directories reported by both native hooks, saved state while running, moved the fixture home aside and restored offline. It reopened both sessions directly through Core and verified both launchers after uninstall. The test does not exercise automatic scheduling of authenticated vendor sessions. Live updates, native update suppression, user project trust, Unraid compatibility and reboot recovery remain server gates.

## 0.4.0 CI artifact

[CI](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49186027841) passed at `fafbb09902c7a4e1ffa02ccae9d1d053451ec6db`. Package SHA256 `9ead7316b753a205e154b947ec94909aaad7f13ca1fe3820fee64b61e87481f5`. Manifest SHA256 `e168b8fcb95b22675c80b95c0da40a3573b3311ce8473f0e97224ed5ab820284`.

## 0.4.0 desktop recovery

The network-isolated UID 0 lab used real Core 0.1.23 and a synthetic Rust agent. It verified interactive hook capture, shutdown intent, cached Core startup, exact resume arguments, a working directory with a space, an idle signal, no task input and no duplicate launch. A missing directory stayed missing. Remapping required confirmation. Dismissal preserved the transcript.

A separate offline Claude Code 2.1.346 probe used a fabricated JSONL conversation and dummy key. Core launched Claude in `/moved` with the original UUID from `/original`. The original marker appeared, SessionStart reported the same UUID and new directory, and Core reported idle. The original transcript remained the only matching file. Conflicting copies require review.

The automated controller has not been verified with authenticated vendor conversations, production mounts, remote clients, real array cycling or a cold boot. Those gates remain open.

## 0.3.0 desktop verification on 2026-12-13

[CI](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49182347726) passed at `d1235841d968f2c0b0dbcff2aa08407ec3991592`. Archive SHA256 `b350d8903cc09778e322dc5ad9a9ec5ba6d921089910d86622f24812803410c3`. Manifest SHA256 `28b536bf1fb5cb3930295caad246ba9d651ed878cb458788d5e2bb24bca5a6fe`.

The Linux x86_64 bubblewrap fixture ran the pinned Herdr Core 0.1.23 binary as isolated UID 0 with no network. The confirmed background request installed the local archive. The connector returned the same PID after a repeated start. A disposable terminal blocked disable. The fixture stopped Core within an eight-second budget, discarded RAM and removed download access. Offline startup restored the same Core identity. Disabling idle Core removed the connector.

The tests cover unmounted storage, unready agents, a foreign launcher, corrupt downloads, snapshot contents, private state and confirmed PHP requests. No remote SSH client, real conversation, production upgrade, array event or reboot was exercised. Keep Core disabled on production. A crashed Core with a stale process record requires review.

Milestone 2 passed [CI](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/actions/runs/49167412813) at `1a9328278ca6b25a849faa479efabe7c90bdcb20`. The archive SHA256 was `327bde92574a5d3ea586d7daab8f597f9dcecae53e86f99313d4dacab7855f4e` and the manifest SHA256 was `b6c51a17e0bc69cae0f43a24a4fe79fd5f15d865c0f77ac173c26f5a0b69537a`.

## 0.2.0 desktop verification on 2026-12-13

On x86_64 Linux with Rust 1.96.0, `packaging/verify.sh` passed 156 test executions across both feature configurations and package verification. The static musl build passed. Local archive SHA256 was `b8ff37a6941f184ebd783d6bdd55e7d6a9348178464a5ed9a58361028fad7837`. Local manifest SHA256 was `c269321e4d1b67f73f6d5ea3595cd8c01533ae3fc429d71ee3121795ac80fa7e`. Use the CI artifact and its own checksums for deployment.

Disposable homes with real downloads exercised Claude 2.1.332 → 2.1.346 → offline rollback. A modified RAM executable failed comparison before execution. Codex 0.177.4 → 0.177.3 → 0.177.4 exercised Cosign 3.1.6, the package ownership probe, cached verifier, launcher selection and dedicated daemon staging. The daemon selector and saved CLI matched after both switches. Running process tests used disposable stand-ins. No authenticated session, live daemon restart, array event or reboot was tested. A failure to write the ownership journal after publishing a package can leave an untracked release. Cleanup leaves unproven files alone.

The read-only BadDong check found pilot 0.1.5, GNU tar 1.35, gzip 1.15 and curl 8.23.0. Claude reported ready. Codex reported native update policy drift. Live upgrade, policy repair, shutdown and cold boot remain open. Independent review used Claude Opus 5.5 and passed after revisions.

## Desktop verification on 2026-12-12

The local working tree on `feat/desktop-manager` was tested before commit. Run `packaging/verify.sh` on the reviewed commit to reproduce the checks and generate the two release checksums. No production data or remote server was used.

| Check | Result |
| --- | --- |
| Rust format and Clippy with warnings denied | Passed for both feature sets |
| Rust tests with test support | 111 passed |
| Rust tests without default features | 18 passed |
| Post-build package tests | 2 passed, including the artifact test deferred in both earlier runs |
| PHP page and handlers, JavaScript and shell syntax | Passed |
| Static musl archive, manifest and both checksums | Passed |
| Local Chromium dashboard with synthetic responses | Passed |

The package test substitutes private temporary paths and mock commands. A corrupt archive never reached shutdown. Both a failed and a successful package replacement called the resume handler. Other fixtures covered read-only adoption checks, conflicting schedules, duplicate cron rollback, restore during cron failure, failed uninstall and overlapping maintenance and array stop.

Independent standalone review used `claude-opus-5-5` before implementation and again after changes. A follow-up review found no confirmed defects in the revised cron rollback, preflight and maintenance admission paths. The review used source and tests. Actual Unraid event ordering, package installation, vendor behavior, authentication and session recovery still require [server validation](server-validation.md).

### Post-push audit

Three standalone Claude Opus 5.5 reviews (`claude-opus-5-5`) examined storage and snapshots, lifecycle and migration, and agent sessions, updates and web requests. Follow-up review covered the fixes. A synthetic Codex job with a missing supervisor reproduced a skipped Claude final save. The corrected manager saves the unaffected tool and reports uncertain worker exit. Regression tests also cover unreaped supervisors, a second shutdown error and nested mount identities. Real Unraid mount layouts and service ordering still require verification.

## Historical baseline

Validated on 2026-11-12. This evidence covers desktop fixtures and package inspection only. Production wasn't installed, migrated, rescheduled, or used as a test target.

## Environment and results

Rust and Cargo: 1.96.0. PHP CLI: 8.3.6. Release target: x86_64-unknown-linux-musl. PHP/musl packages were extracted under a private `/tmp` build-tools directory because system package installation required an unavailable sudo password. No system libraries were replaced.

| Check | Actual result |
| --- | --- |
| `cargo fmt --all --check` | Passed |
| `cargo clippy --locked --all-targets --features test-support -- -D warnings` | Passed, no warnings |
| `cargo clippy --locked --all-targets --no-default-features -- -D warnings` | Passed, no warnings |
| `cargo test --locked --features test-support -- --include-ignored` | 51 passed, 0 failed, 0 ignored |
| `cargo test --locked --no-default-features` | 10 passed, 0 failed, 1 artifact test ignored in this invocation. That test passed in the fixture-feature run above |
| PHP syntax, both request files | No syntax errors |
| `node --check unraid/scripts/settings.js` | Passed |
| `bash -n packaging/build.sh` and `sh -n` on all hooks | Passed |
| Static package build | Passed, approximately 1.6 MB `.txz` with SHA256 manifest |
| ELF inspection | ELF64 x86_64, no interpreter or shared-library dependency |
| Artifact inspection | Root-owned files, staging root 0755, no vendor packages or CLI state, dependency notices present, release rejects fixture roots |
| `git diff --check` | Passed |

Local PHP test commands used `AI_CLI_MANAGER_PHP=/tmp/ai-cli-manager-build-tools/root/usr/bin/php8.3`. The package build used `CC_x86_64_unknown_linux_musl` and `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER` pointing to `/tmp/ai-cli-manager-build-tools/musl-gcc`. Normal CI uses runner-installed PHP and musl-tools.

## Coverage

| Area | Evidence |
| --- | --- |
| Storage boundaries | Missing mounts never create persistence paths. Pinned-handle test renames the mounted-path fixture and proves writes don't redirect to replacement rootfs paths |
| Persistence | Missing marker/source/dependency/package, partial transfers, disk-full exit, capacity preflight, unchanged failed-backup receipt/selector, current/previous retention, private permissions |
| SQLite | Live WAL snapshot, quoted filenames, corruption, bounded busy deadline, deleted databases, and a database created during rsync with an open WAL writer |
| State and links | Complete Codex package/helpers, missing/escaping helper, external absolute/relative auth links preserved without copying targets, missing required target, runtime socket link exclusion |
| Updates | Automatic OFF with Update Now, identical/newer manual versions, failed candidate rollback, install success with persistence failure, fresh Codex opt-in, updater metadata exclusion and daemon package preservation |
| Migration | Claude and Codex takeover, both schedule copies, retained legacy state, independent jobs, unknown scripts, existing legacy lock, cron failure, concurrent unrelated edits, multiple cron lines, interrupted-journal recovery and schedule gating |
| Lifecycle | Detached writer cancellation/reaping, same-tool Busy, stale cron OFF, post-registration cron filtering, bounded stop/final backup, uninstall preservation, notification deduplication/reset |
| Web boundary | Auth/CSRF rejection, strict action/field/type allowlists, fixed arguments, consent and settings stdin, command/path injection rejection |
| Integration | Inert initial startup, explicit adoption, state change/backup, offline RAM loss/restore, disable preserving persisted state |

Tests use synthetic installations. They don't execute the supplied legacy persistence scripts or official vendor installers against a real CLI home. Fault fixtures exercise selected publication/migration interruption boundaries rather than proving every possible crash instruction.

## Independent review

One independent read-only review was performed, as authorized. It found five actionable defects. All five now have focused passing regressions:

- New-database/WAL discovery race: filename exclusions, stable source/staged database inventories, failed publication on changes.
- Interrupted migration scheduling: jobs, cron, and readiness gate nonterminal journals. Recovery refreshes cron before returning.
- Codex updater metadata overwrite: candidate copies exclude selection metadata and the daemon tree.
- False verified-policy claim for a newer manual version: verification now requires the installed version to match the approved target.
- Relative external auth links: validation resolves the intended live location without copying the external target.

The review also identified missing dependency notices and private staging-root archive permissions. The package now retains exact resolved dependency notices, SQLite's upstream public-domain notice, and a 0755 staging root. A separately discovered completed-supervisor/uninstall race now has a regression proving supervisors finish before cron refresh.

The reviewer didn't independently re-review subsequent fixes. The final command results above were run after those fixes. Actual native UI rendering, Unraid event/cron semantics, production-sized timings, and vendor updater behavior remain in [server-validation.md](server-validation.md). No public release or Community Applications submission was performed.
