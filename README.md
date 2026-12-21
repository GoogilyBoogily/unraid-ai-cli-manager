# Unraid AI Agent Manager

See the [AI Agent Manager roadmap](docs/roadmap.md) for planned milestones and release gates.

One Unraid plugin for root's host-native Claude Code, Codex, OpenCode and Pi Coding Agent installations. The backend and its tests are Rust. PHP provides the native Settings page, and shell scripts only enter lifecycle hooks or build packages.

**Pilot build. Server validation is in progress.** Installation and adoption have been exercised on one Unraid 7.4.1 host. The package targets x86_64 Unraid 7.3.4 through major version 7. Unraid 8 and prerelease OS versions are excluded. Compatibility bounds aren't a claim that every accepted version has been tested.

Unraid displays release 0.10.4 as `0000.0010.0004`. See [version ordering](docs/distribution.md#version-ordering) for the mapping.

## Dashboard in 0.9.5

Open **Settings → AI Agent Manager**. Overview shows state readiness and save activity. Expand **Details and sign-in** to check local credentials or **Restore and manage versions** for rollback. Use **Agents** for per-tool policy, **Herdr** for Core, **Skillshare** for shared skills and instructions, **Settings** for global timing and retention, and **Diagnostics** for alerts and job results.

In **Sessions**, initialized agents show their recent history immediately. Expand a project for details and clipboard actions. To launch another conversation, choose **New session** and enter an absolute, existing project directory without symlinks. Start runs the managed launcher as root with native credentials. The page selects [restricted launches](docs/herdr-integration.md#restricted-launches) by default for Claude and Codex. Check project trust and billing first. Use Herdr for interaction. A new terminal appears in the session list after the agent reports its ID. Until then, check Herdr before starting another.

Rename and group change private manager metadata. Groups sort within each page. Stop requires confirmation and a matching managed terminal, process and boot. It can lose unsaved work. Resume a closed session or retry a pending or uncertain session only after checking Herdr for existing work. Both require a matching saved and live transcript. Retry never sends the previous task. Recovery journal v2 reads v1 records. Older builds cannot read v2 journals or the new diagnostic settings. Preserve the prior settings and journals before upgrading. A downgrade requires restoring those matching copies with the manager stopped. Review any sessions started since the upgrade manually.

## Skillshare

[Skillshare](docs/skillshare.md) is optional and starts disabled. Install the shared CLI from **Settings → AI Agent Manager → Skillshare**, then approve a mounted source separately for each initialized agent. Claude Code and Codex can use an optional machine folder for server-specific skills and instructions. Use **Review every change** to require approval before applying new content. Local edits always require a decision.

## Providers and authentication in 0.6.0

Status reports local `authentication_evidence` separately from the existing `authentication` field. Missing, invalid, expired without refresh, unknown and unsupported credentials block session admission. A saved credential or a possible refresh permits an attempt. Only the CLI can verify the account. Status never contacts the provider.

Use a root terminal after initialization. Run `ai-cli-manager auth --tool codex` for device sign-in. Substitute `claude`, `opencode` or `pi --provider NAME` for the corresponding native login. Add `--logout` to sign out. Complete the vendor prompts, then check the returned save job in Overview. Authentication terminals are excluded from managed recovery.

In **Providers**, save a base URL, protocol and default model. Assign it to one agent at a time. An override replaces the model for that agent. Each assignment replaces its key. Use HTTPS for both Unraid key entry and remote providers. Local HTTP is limited to keyless localhost and private or loopback IPv4 endpoints. The optional model check sends the assigned key to the endpoint and queries its models list. It does not run inference or verify billing.

| API | Agents |
| --- | --- |
| Chat Completions | Pi, OpenCode |
| Responses | Codex, Pi, OpenCode |
| Anthropic | Claude Code, Pi |

Start an assigned session with `ai-cli-manager launch --tool codex` or substitute the agent name. Native launch commands keep their own configuration. Claude with a native credential file requires the official endpoint. Agent extensions, local project settings and child processes run as root and may access environment variables. Use only trusted projects. Each agent controls retries and routing. Reconnect assigned sessions manually to avoid automatic billing changes.

**Encryption is optional and off by default.** Before enabling it, arrange to restore the same 32 random bytes from an independent secure store to `/run/ai-cli-manager/credentials.key` on every boot before agent restore. Use a root-owned regular file with mode 0600 and no links. Keep the key off flash and separate from appdata. A missing or incorrect key blocks access. Restore the original key and retry. Losing it can also lose access to OpenCode conversations.

The per-agent checkbox protects new saves of the native credential file, including the whole OpenCode database. The provider checkbox separately protects the assigned API key in `/mnt/user/appdata/ai-cli-manager-providers/providers.json`. Both use AES-256-GCM. Live files remain usable in RAM. Earlier generations, arbitrary secrets in configuration and transcripts, and legacy copies retain their existing protection. Confirm a successful save before shutting down. Generation format 4 requires 0.6.0 or later. Avoid downgrading the manager over these saves.

**0.4.0 adds [automatic recovery through optional Herdr Core](docs/herdr-integration.md).** Core remains disabled by default. Keep it disabled on production pending lifecycle validation. From 0.9.1, automatic recovery is off by default for each agent, including Claude Code and Codex on upgrade. Review pending sessions before opting in under **Agents**. See [recovery permissions](docs/herdr-integration.md#recovery-permissions).

**0.2.0 changes how releases are selected.** Existing installations keep monitoring and saving state. For each tool, open Agents, review the channel and automatic update setting, then enable **Allow vendor downloads after review**. Replace the legacy highest verified policy with a supported channel or a pin. Fresh installations default to stable releases with automatic updates enabled.

## Adapter capabilities

**0.5.0 desktop preview.** OpenCode and Pi start disabled. Use **Initialize/Adopt** for a fresh installation. The manager refuses unrelated launchers. Review existing Pi state before initialization. OpenCode uses a separate profile and needs its own sign-in.

| Agent | Session evidence | Provider and extension state | Automatic recovery |
| --- | --- | --- | --- |
| Claude Code | Hook and project JSONL | Native settings, credentials and plugins | Requires root consent and safe permissions |
| Codex | Trusted hook and rollout JSONL | Native config, authentication and SQLite | Requires root consent and safe permissions, no unrestricted host execution |
| OpenCode 2.5.1 | TUI route and SQLite session ID | Private XDG profile, plugins and active credential record | Separate root consent, original directory only |
| Pi 1.10.0 | Extension and unique version 3 session header | Agent settings, models, auth and extensions | Separate root consent, original directory only |

All four support scheduled saves, manual updates and version selection. Only Codex has daemon tracking. OpenCode and Pi can activate a release alongside an older running process. See [desktop validation](docs/desktop-validation.md) for the limits of the session tests.


Each tool in schema 1 status includes a `capabilities` object even when runtime status is unavailable. Its booleans describe support for credential file detection, hooks, session discovery, a manual resume command, daemon detection and side-by-side activation. Check readiness and policy separately. A supported feature can be disabled, unconfigured or awaiting verification.
For adapters without credential detection, authentication reports `unsupported`. Treat it as unverified. A session without a supported resume command returns `null` for `resume`. Claude and Codex continue returning command strings.

The Settings page and notification event name changed from AI CLI Manager to AI Agent Manager. Update filters matching that text. The plugin ID, URL, executable, schedule files and data paths stay unchanged.

## Behavior

- Install the plugin, then explicitly Initialize/Adopt each tool. Installation alone enables nothing.
- Each tool has independent Enabled and Automatic updates settings. Automatic updates defaults ON, with checks at 04:00 server time. Update Now uses the same backend and works with automatic updates OFF.
- A Rust monitor watches live state with inotify. Periodic saves run every 15 minutes by default. Choose 5, 15, 30, or 60 minutes.
- Live state stays in RAM. State saves default to the existing appdata roots. Each tool can [switch to a different mounted folder](docs/recovery.md#change-storage). The manager retains the current and previous recovery points and preserves legacy migration data.
- Disabling a tool pauses scheduled work. It preserves installed tools, saved state, settings, and native updater suppression. It doesn't reactivate UserScripts.
- Manual vendor update commands remain available. Unknown versions need attention but may continue validated persistence. The manager never automatically downgrades them.
- Updates leave running sessions alone. Array shutdown stops managed Core and its terminals. A running Codex daemon isn't updated or restarted. Status reports running daemon versions and pending restarts separately.

| Tool | Live state | Default persistent root | Launcher |
| --- | --- | --- | --- |
| Claude Code | `/root/.claude`, `/root/.claude.json` | `/mnt/user/appdata/claude-code` | `/root/.local/bin/claude` |
| Codex | `/root/.codex` | `/mnt/user/appdata/codex` | `/root/.local/bin/codex` |
| OpenCode | `/root/.opencode-managed` | `/mnt/user/appdata/opencode` | `/root/.local/bin/opencode` |
| Pi | `/root/.pi/agent` | `/mnt/user/appdata/pi` | `/root/.local/bin/pi` |

All agents also get `/usr/local/bin` convenience links. No credentials, histories, databases, snapshots, or vendor packages belong on the flash drive. Only manager settings, migration metadata, and the manager's own package live there.

## Choosing a release

**Vendor stable** follows Claude’s stable channel or Codex’s latest production channel. Claude also supports **Latest release**. **Pin** accepts an exact numeric version such as `2.1.332`. Channel lookups happen during downloads and update checks. Boot recovery and status stay offline. Pilot compatibility is reported separately.

**Update Now** and the 04:00 job skip an equal or newer installation. To return to an older configured version, close your sessions and confirm **Restore configured version**. The worker checks your selection again before proceeding. It stages the new release in RAM and retains the previous release.

Claude can switch versions for new sessions while existing processes finish on the old executable. Select **Wait for active sessions** to defer the switch. Codex waits for active CLI sessions. Its separate daemon can keep running on the previous version. When a dedicated daemon selector exists, the manager stages the matching package for its next natural start. The manager never closes running sessions. The watchdog retries deferred automatic updates every minute while the array is up. Turning off automatic updates cancels the pending request. Manual requests report active sessions so you can retry when ready.

Claude downloads require a signed manifest from the embedded Anthropic key, a matching size and SHA256. Codex downloads require matching release digests, a checksum list and a Sigstore signature from the OpenAI release workflow for that exact tag. The manager fetches Cosign 3.1.6 on demand, caches it under Codex appdata and checks its pinned SHA256 in private RAM before each execution. Verification may require network access to Sigstore. Manual terminal commands run outside these checks.

**Roll back** selects one of two retained releases after you close sessions. It leaves configuration, conversations and databases in place. Older versions may be incompatible with newer state. After two unaccepted switches, further updates pause. One additional rollback remains available. Check the result before choosing **Accept**. Acceptance releases all pending recovery points for that tool to normal retention on the next save. A rollback marks the replaced release as failed. Scheduled checks skip failed releases. **Update Now** retries the selected release.

The default reserves are 5 GiB of storage and the larger of 1 GiB or 5% of RAM. Configure these under Storage. Updates also need staging space. State saves can use the reserve. **Measure storage** reports regular-file logical size, allocated blocks and estimated space reclaimable by cleanup. Filesystem compression, snapshots and shared extents can affect actual free space.

### Upgrading from the 0.1.3 pilot

Codex may show **Needs attention** because earlier builds did not manage the daemon’s own updater. Review the live configuration and any legacy schedules before using **Initialize/Adopt** to repair policy. This sets `updater.autoUpdateEnabled` to false in `/root/.codex/app-server-daemon/settings.json` even before the first daemon start. It preserves other preferences and existing administrator restrictions. Manager scheduling remains independent. Finish active work before any manual restart. Only server-approved versions without pending restarts qualify for verified status.

See the [updater evidence](docs/upstream-contracts.md) and [Herdr recovery plan](docs/herdr-integration.md). The manager downloads Core only when you enable it.

## When state gets saved

Pick a default profile in Settings. Each agent can inherit that profile or choose its own.

| Profile | Quiet time | Maximum wait during continuous edits | After a hook |
|---|---:|---:|---:|
| Fast | 5 seconds | 1 minute | 1 second |
| Balanced (default) | 30 seconds | 5 minutes | 5 seconds |
| Conservative | 60 seconds | 10 minutes | 15 seconds |

Credential changes and launcher switches request a save immediately. The monitor follows its save job to completion. Failed saves retry after 5, 15, 30, 60 and 120 seconds, then every five minutes. A successful save resets that delay.

These are scheduling targets. Busy workers, unavailable storage and failed saves can delay persistence. Check the last successful save before restarting. A one-minute watchdog can start the monitor up to three times in five minutes. Periodic saves continue independently.

The manager uses `SessionStart`, `Stop` and `SessionEnd` to track sessions and request a save. It installs commands in [Claude Code settings](https://code.claude.com/docs/en/hooks) and uses [Codex managed hooks](https://developers.openai.com/codex/hooks/#managed-hooks-in-local-codex) in `/etc/codex/requirements.toml`. The hook reads session metadata locally and sends only the tool name to the monitor.

Enabled Codex installations get the three fixed manager commands during initialization, restore and plugin upgrade. They need no manual trust prompt. The manager removes matching legacy groups from `~/.codex/hooks.json` and leaves other hooks and trust decisions alone. Disabling Codex management or uninstalling removes the managed commands. Existing processes can retain their prior configuration. Check `/hooks` in a new Codex session without interrupting ongoing work.

**Managed** means the commands are configured. **Active** means the monitor received a signal this boot. **Disabled by policy** means the manager found an explicit hook opt-out in Codex configuration. If hooks are missing or disabled, filesystem monitoring and periodic saves still work, but the session list can have gaps.

## Desktop development

Use Rust 1.96.0 and an x86_64 Linux desktop with rsync, PHP CLI, Node.js, Python 3.11+, GNU tar, xz, binutils, and musl-tools. The pinned toolchain supplies rustfmt and Clippy. No production SSH connection is required.

```bash
rustup target add x86_64-unknown-linux-musl
packaging/verify.sh
```

If PHP isn't on PATH, set `AI_CLI_MANAGER_PHP` to its CLI executable. For a relocated musl compiler, set `CC_x86_64_unknown_linux_musl` and `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER` to its wrapper before building.

Fixtures use private temporary roots beneath `/tmp` and synthetic tool packages. `test-support` is required for fixture-root/program overrides. The production build rejects `AI_CLI_MANAGER_TEST_ROOT`, and the package builder checks that guard. Tests don't read or copy production CLI homes. Never package a test-support executable.

`packaging/build.sh` writes the static Slackware archive, Stable and Beta manifests, build provenance and SHA256SUMS to `dist/`. From a clean checkout, run `packaging/reproduce.sh` after verification to compare an independent build. See the [distribution guide](docs/distribution.md) for channel selection and promotion. It doesn't bundle vendor CLIs or replace system libraries. Codex downloads also need GNU tar and gzip. Runtime requirements are rsync, curl, sha256sum, mountpoint, bash/sh, logger, and Unraid's notify/update_cron helpers. JSON/TOML parsing, SQLite, locks, and time limits are handled by Rust and privately linked SQLite.

Actual desktop results and review corrections are recorded in [desktop validation](docs/desktop-validation.md). Release packages retain dependency license/notice texts under `/usr/share/doc/ai-cli-manager/licenses`.

## Server review and installation

First review the pushed source and [server validation gates](docs/server-validation.md) on the server. Don't install a desktop artifact as if it had passed those gates.

After supervised validation and a reviewed beta release, install the published raw `ai-cli-manager.plg` URL through Unraid Plugins > Install Plugin. The release's root manifest must reference its immutable release package and checksum. Open Settings > User Utilities > AI Agent Manager, then follow [migration](docs/migration.md) for an existing UserScripts setup. The Plugin Manager post-hook reconciles cron after registration, and array start/settings changes reconcile it again.

Authenticate in a root terminal using `claude` or `codex login`. The settings page never asks for tokens. Existing credentials and user configuration are retained. Fresh Codex installs leave execution policy alone unless you explicitly select unsandboxed host execution with on-request approvals. The documented initramfs sandbox limitation still needs testing on Unraid.

No Docker execution, embedded terminal, or multi-user support is included.

## CLI and status

```bash
ai-cli-manager preflight --tool all --json
ai-cli-manager status --tool all --json
ai-cli-manager backup --tool claude --json
ai-cli-manager restore --tool codex --json
ai-cli-manager update --tool all --json
```

Use [preflight before adoption](docs/server-validation.md#read-only-preflight). It checks the current host without starting either CLI or changing schedules. For ongoing readiness, use `status` and check `tools.<tool>.accepting_sessions` for every required agent. This describes local readiness. It cannot verify remote credentials or establish that an individual conversation will resume.

The supported verbs are `preflight`, `status`, `sessions`, `restore`, `backup`, `install`, and `update`. `install` uses the managed update path after initialization. First-time setup is explicit in Settings. Responses are JSON, including when `--json` is omitted. Long operations return job identifiers, and status exposes each tool's last job. Private `__internal` commands serve hooks and the page and aren't a supported automation interface.

Status separates disabled, waiting for storage, busy, ready, restart required, and needs attention. A successful installation with failed persistence is a failed job with `installation: succeeded` and `persistence: failed`. It doesn't claim the new version survived reboot. Error messages omit command output, credentials, and user file contents.

## Persistence limits and recovery

Never create anything beneath `/mnt/user` before the share mount succeeds. Storage jobs pin checked directory handles so a mount-path race can't redirect backup writes onto rootfs. A missing live source or initialization marker blocks backup.

Each SQLite database uses the backup API with bounded busy retries and `quick_check`. Each database is consistent individually. An online backup isn't a transaction across every application file. Regular files can change while the application runs, and locks serialize manager jobs rather than application writes. External state links remain links and their targets aren't included. Package links must resolve inside their package tree. Runtime links into `/tmp` and `/run`, sockets, caches, PID files, and runtime locks are excluded.

Full copies need room for a new generation while retaining the previous two. The capacity preflight includes a 64 MiB reserve and may conservatively reject a backup. It doesn't reserve space against other writers. Copy or validation failure preserves the committed selector. No shared writable inodes are used between generations.

Shutdown rejects new work, cancels workers, and attempts final backups inside a 120-second total budget. Worker supervisors retain locks while descendants remain. A kernel-blocked process may outlive that budget, which produces an explicit drain failure rather than a success claim. Validate actual Unraid shutdown behavior before release. RAM installations remain after array stop, but array-backed workspaces may be unavailable.

Uninstall drains work, attempts the bounded final backup, clears only the manager schedule, and removes manager package files. It preserves installations, appdata, settings, original scripts, and legacy schedules in their disabled state. See [recovery and legacy export](docs/recovery.md).

## Releases and Community Applications

Public CI checks reproducibility. The manual Development workflow stages a private draft for supervised validation. Beta and Stable reuse the tested archive. [Server acceptance](docs/server-validation.md) and Community Applications review remain open.

[Project](https://github.com/GoogilyBoogily/unraid-ai-cli-manager) · [Support/issues](https://github.com/GoogilyBoogily/unraid-ai-cli-manager/issues) · [Upstream contracts](docs/upstream-contracts.md)

Manager code and original icon are MIT licensed. Vendor CLIs download from official sources and retain their own licenses. This project isn't endorsed by Anthropic, OpenAI, or Lime Technology.

### Readiness and diagnostics

Use `ai-cli-manager status --tool all --json` before launching an external consumer. Check each required tool independently. A tool with unreadable status returns `status_unavailable: true` and refuses session admission. Treat missing fields as unavailable.

- `operational` requires an enabled, initialized tool with a boot marker, a valid live installation and no interrupted migration. `vendor_approved` reports pilot testing independently.
- `authentication: file_present` means a nonempty credential file exists. Sign-in, external authentication and token validity require terminal verification.
- `conversation_recovery: state_ready` means live state and a committed recovery point are available. A fallback reports `previous_generation`. Neither proves a specific session can resume.
- `accepting_sessions` is a conservative local preflight. It also requires local credentials, current policy, idle workers, no stop in progress, no reported errors and no pending restart. Check `restart_reasons` for policy, CLI and daemon changes. Recheck before launch. Monitor errors appear separately because periodic saves continue. Status reserves no resources.

Settings → AI Agent Manager → Diagnostics → Notifications and diagnostic logs controls native Unraid alerts. Failures are enabled by default. Identical failures repeat after 60 minutes per tool and operation by default. Zero suppresses repeats until the failure clears or changes. Resolution notices and session recovery summaries are opt-in. Warnings exclude routine resolutions and successful resumes. Alerts exclude warnings too. Use the test button to check routing.

The dashboard shows the latest 32 job events per tool in RAM. Optional persistent worker logs rotate in the private tool storage root as `ai-cli-manager-events-0.jsonl` (newest) through the configured file count. Defaults are three files of 256 KiB each. Reducing limits expires excess files on the next write. Disabling logging leaves existing files in place. Supervisor events, including queued cancellations and worker timeouts, stay in RAM. Only the worker writes persistent logs while its supervisor holds the tool lock. This keeps cancelled jobs from opening storage during shutdown. Log entries contain time, tool, operation category, outcome and error codes. Never attach CLI homes or credentials to a report.

### Session metadata

Open **Sessions** or run `ai-cli-manager sessions --tool claude --offset 0 --json`. Use `codex` for Codex. Each request returns up to 20 sessions, newest observation first. The dashboard puts running and resuming sessions first on each page, followed by pending and review items. Treat IDs and working directories as private. The normal status response and job diagnostics omit them.

A hook records the session ID, first observed directory, activity time and state in a private RAM index. A boot ID and process identity help distinguish running sessions from interrupted ones. Each agent’s regular save includes the index. **Save State** saves the entire agent. Changes since the last successful save can be lost on power failure.

| State | Meaning |
| --- | --- |
| Running | The recorded agent process still exists on this boot. A shared host process can outlive a conversation. |
| Resuming | A Codex client requested this ID in the original directory. The manager has not confirmed that the conversation loaded. |
| Interrupted | An open record survived a reboot or the observed process exited without an end hook. |
| Unconfirmed | No agent ancestor could be verified. Check your terminal. |
| Closed | Claude reported clear, resume, logout or prompt exit. |
| Ended | The end hook did not establish intent. Codex reports the same reason for several kinds of termination. |

With Core enabled, the manager can reopen an interrupted conversation at an idle prompt. It sends no task input. An interrupted index entry alone cannot trigger recovery. Check for an existing session and open the original directory before using the copied command. An unavailable directory leaves the record intact. Missing or disabled hooks and sessions started before adoption can leave gaps.

Settings keeps closed and ended metadata for 30 days by default. Set 0 for open records only or choose up to 365 days. The list filters expired entries immediately. Hooks and state saves prune them. Previous immutable recovery points retain their original data until rotation. Hook input above 64 KiB and indexes above 8 MiB trigger a warning. A malformed index is excluded from the next save. The next valid hook moves a malformed regular index to a private directory under `/root/.ai-cli-manager/session-recovery` and starts a new index. Review the RAM copy before reboot. Interrupted records stay available regardless of retention. If the index fills, the manager reports a warning and preserves existing records.

### Recovery decisions

Check **Sessions** for recovery intent. The private per-agent journal records eligible interactive sessions even when Core is disabled. Dismiss a recovery without deleting the conversation, or remap a pending project after checking the new location.

```sh
ai-cli-manager recovery dismiss --tool claude --session-id "$id" --confirm
ai-cli-manager recovery remap --tool codex --session-id "$id" --cwd "/mnt/user/projects/moved" --confirm
```

Only use a trusted project directory. The manager never creates it. A remap changes the recovery target and preserves the original transcript location. If a session needs review, check for a surviving terminal and verify the ID and project before manually resuming. Closing a viewer leaves the underlying process alone.
