# Managed Herdr Core

## Restricted launches

Under **Sessions**, Start, Resume and Retry default to Claude `--permission-mode plan` or Codex `--sandbox read-only --ask-for-approval on-request`. The dashboard sends `restricted: true` for these choices. Omission keeps the prior manual API behavior. A restricted session retains its mode on later launches, even if you clear the checkbox. Each agent still needs separate permission for automatic recovery.

These options override Claude’s home `auto` default and Codex’s home `danger-full-access` selection for the launched process only. Project, managed and broad shell permission checks still apply. Only use trusted projects and extensions. A plan prompt does not provide OS isolation. If sandbox setup fails on Unraid, investigate before running tools. The manager never retries with broader access.

**Downgrade compatibility.** Preserve matching pre-upgrade recovery journals. Earlier versions reject journals containing the new restricted preference. Before downgrading, close managed terminals and disable Core. Keep the newer journals separate and restore the matching copies while the manager is stopped. Review newer conversations manually before restarting. Removing the field would lose permission information.

## Recovery permissions

Session history works without Herdr. To allow automatic recovery, initialize and enable the agent, start Core, then review pending sessions. Under **Agents**, check **Allow Herdr to automatically resume interrupted sessions as root** for each agent you trust. This can launch pending sessions immediately.

You can revoke permission while Core is offline. Turning recovery off leaves running sessions alone and keeps tracking interruptions. Explicitly disabling Core clears recovery permissions. Enabling a previously disabled Core also clears stale permissions from older versions. Routine restarts preserve permission.

Upgrades from 0.9.0 leave Claude Code and Codex automatic recovery off until you opt in. Their manual Start, Resume and Retry actions remain available. OpenCode and Pi retain existing consent and require it for manual launches too. In JSON status, check each tool’s `root_recovery_consent_required`. A value of `true` blocks automatic recovery. Other readiness and trust checks still apply after consent.

Before downgrading to 0.9.0, clear Claude and Codex recovery permissions and disable Core. That version rejects explicit permission for those agents and automatically resumes eligible sessions whenever Core is enabled.

## OpenCode and Pi in 0.5.0

Automatic recovery requires **Allow Herdr to resume interrupted sessions as root** separately for each agent. Review trusted extensions and project configuration before enabling it. Pi can run shell commands without a built-in approval gate. OpenCode uses standalone mode, with configuration under `/root/.opencode-managed/config/opencode`. The manager blocks automatic recovery on detected allow rules or unreadable permission settings. This check cannot audit arbitrary extension behavior.

The OpenCode TUI plugin reports the current route. Recovery checks an unarchived top-level session and directory in both SQLite copies. The Pi extension reports UI lifecycle events. Recovery checks the exact session header and directory in both copies and passes the unique live file path to Pi. Neither adapter supports project remapping. Disabled extensions or missed hooks can prevent recovery. Unconfirmed intent needs review. Never use a recent database entry alone as evidence that a session was active.

## Desktop preview in 0.4.0

Core is optional and disabled by default. Keep production activation pending until the lifecycle gates pass. Test on BadDong before DongDaDong. Each host has an independent identity. Desktop, mods and the iPhone client stay off Unraid.

In **Herdr → Herdr Core**, confirm **Install and enable**. The worker checks mounted storage and requires every enabled CLI to accept sessions. The first install downloads the official [Linux x86_64 archive](https://releases.herdr.dev/core/0.1.23/herdr-core-linux-x86_64.tar.gz). The archive and executable must match the SHA256 pins in `src/herdr/package.rs`. Core is never bundled. Subsequent starts use the verified local copy offline.

Read `ai-cli-manager status --tool all --json` and inspect `herdr`. The version is the pinned target. Ready means a verified process owns the private socket and storage is available. It does not verify client access, authentication or conversation recovery. The Tailscale flag checks only for a local interface.

Use existing SSH access. From a trusted client run `hc machine add root@HOST` with the LAN or existing Tailscale hostname. Omit `--install`. For iPhone use the existing SSH connection. The managed `~/.local/bin/herdr-core connect` forwards to the private socket. The manager leaves ports, keys, access controls and client settings alone. **Anyone with access to this endpoint has a root shell.** Review [Core security](https://github.com/herdrdev/herdr-core/blob/master/docs/security.md) and [remote machines](https://github.com/herdrdev/herdr-core/blob/master/docs/machines.md).

From 0.9.2, Core runs from `/root/.ai-cli-manager/herdr/hc` in private RAM. The manager stages the binary there, verifies its digest and restores it offline from the appdata cache after reboot. Keep `/run` mounted with `noexec`. The socket and process record stay there. If Core is running under a manager older than 0.9.2, close its terminals and disable it before upgrading, then re-enable it.

The live home is `/run/ai-cli-manager/herdr/live`. Initial startup and orderly stop save identity, workspace documents and supported TOML settings to `/mnt/user/appdata/herdr-core/state.json`. The last distinct snapshot stays in `previous.json`. A power loss can lose changes since the last save. Runtime files including terminal launch instructions stay in RAM. A stale process record blocks automatic relaunch. Inspect the process and holders before attempting cleanup. Close active terminals before disabling, upgrading or uninstalling. Disable keeps the cache and state. Disable before downgrading to an older manager that cannot read the enabled setting.

Run `HERDR_CORE_ARCHIVE=/path/to/herdr-core-linux-x86_64.tar.gz tests/herdr-core.sh` with bubblewrap, jq, util-linux and user namespaces. The isolated fixture uses a local archive and no network. It exercises a disposable terminal. It never contacts a server.

## First finding

An isolated Linux namespace with UID 0, scratch home, no systemd user manager and no network reproduced the constraint on 2026-12-12. Herdr Core 0.1.23 started and answered `hc server status`. Its log explicitly disabled OSC 7577 resume for elevated users. [Herdr's startup check](https://github.com/herdrdev/herdr-core/blob/master/crates/herdr-core/src/resume.rs) and [Unix identity check](https://github.com/herdrdev/herdr-core/blob/master/crates/herdr-core/src/platform/unix_resume.rs) explain why. Do not patch out that check. A kept shell alone does not recover a conversation.

Codex [0.177.4](https://github.com/openai/codex/blob/rust-v0.177.4/codex-rs/tui/src/app/terminal_resume.rs) emits signed resume instructions for eligible local threads. They include the original executable and can omit the working directory. No equivalent registration was found in the 0.174.0 TUI source. The installed CLI and daemon have different versions. A newer daemon alone cannot supply this terminal behavior. Claude support remains unproven. Recheck upstream before implementing a controller.

A second isolated probe ran a disposable sleep process with `hc run --bg --name restore-1 --label manager=test --cwd "/root/hello world" -- /bin/sleep 12`. A repeated server start returned the same PID. A duplicate live name failed with `name_taken`. The label filtered `hc ls --all --json` correctly but did not appear in its rows. Stopping Core ended the child. This proves neither CLI recovery nor durable close detection. Use an opaque stable terminal name, a manager label and a private name-to-session map. Capture intent before stopping Core.

## Session recovery

Tracking runs for initialized, enabled agents. The manager checks the managed executable, terminal, arguments and hook owner. Older session indexes remain evidence only. Each agent stores an atomic, compacted journal in `session-recovery.json` beside its generations. A pending RAM copy survives temporary mount loss within a boot. The sessions response flags it with `recovery_dirty`. A power failure before publication can lose that change. The agent’s normal save still owns conversation contents.

The Codex app server can handle multiple clients. Its PID can't identify a conversation. For daemon hooks, Sessions reports `running` only when one interactive standalone client requests that exact session ID in the same directory. A fresh session without a matching client stays `unconfirmed`. If you run `codex resume <id>` and Codex sends no hook, `resuming` means the client requested that conversation. It doesn't confirm Codex loaded it or reached an idle prompt. Neither the request nor the shared daemon can authorize Stop or confirm automatic recovery.

Managed Codex launches use `--no-daemon`. Ordinary shell commands and the shared daemon keep their existing behavior. Codex 0.177.4 [runs pending SessionStart hooks during a turn](https://github.com/openai/codex/blob/rust-v0.177.4/codex-rs/core/src/session/turn.rs#L390). The manager never sends input to trigger one.

For an idle resume without a hook, the manager checks that the claimed terminal's process is the only matching interactive client, with the exact launch arguments and project directory. The same process must hold the [exclusive thread writer lock](https://github.com/openai/codex/blob/rust-v0.177.4/codex-rs/rollout/src/writer_lock.rs) and have the matching transcript open. This can reopen an existing session record. It can't create a record for an unknown conversation. If the client doesn't expose this evidence and no hook arrives, the claim goes to review.

The monitor checks candidates every two seconds. It waits for a verified local Core, restored agents, launch readiness, matching live and committed transcript evidence and the original directory. Missing directories back off to five minutes. Changed project identity, missing transcripts, unsupported policy, ambiguous exits and stale claims require review. Check for elevated user, managed and project settings before attempting a manual resume. Automatic recovery rejects known bypass modes, unrestricted shell grants and unoverridden Codex full host access. It never adds an elevation flag. Sign-in file presence cannot establish a valid account.

The manager records a claim before sending an argument array through Core. It uses the exact session ID, supported model and effort options, and no prompt. It preserves safe terminal names, records existing titles where available and labels new terminals by project. It allows two outstanding launches and spaces launches by at least three seconds. Within 90 seconds, Core must report the claimed terminal idle and the manager must confirm the conversation. The usual confirmation is a matching SessionStart from the claimed process in the target directory. Otherwise review the session. A confirmed fatal signal on a managed terminal permits retries after 10, 30 and 90 seconds. Fifteen healthy minutes reset the retry count. Unexplained disappearance does not trigger a fresh launch.

Closing a client while its agent lives preserves the session. An explicit close reason or dismissal excludes it. During shutdown admission closes, capture precedes managed terminal drain, then Core stops before final agent saves. The cumulative deadlines are 5, 35, 45 and 110 seconds, leaving ten seconds of margin. Independent SSH and multiplexer processes are never signalled by recovery. Any terminal hosted by the managed Core can end when Core stops.

See [recovery decisions](../README.md#recovery-decisions) for confirmed dismissal and directory changes. Disable Core before rolling back to a manager without recovery support. A rollback cannot update the new journal. Recheck outstanding entries before re-enabling recovery.

## Shutdown and acceptance

Close admission, save the active set before draining, and coordinate a graceful Core stop before the manager's final state saves. Prove the server stop's actual effect on children first. Share the existing 120-second budget, reserve time for both CLI saves, and keep the last valid records on failure. No storage-writing descendants may survive unmount. Do not rely on hook filename order alone.

Use disposable projects and accounts on an isolated host. Cover two conversations in one directory, intentional close, disconnected viewers, denied trust, missing storage, missing projects, stale claims, interrupted launch, daemon mismatch, offline cold boot, repeated stop/start and updates during an active session. Verify exactly one idle terminal per expected ID, no new task or input, no duplicate restores, and reconnection from Forseti, Mimir and iPhone. Record counts and pass/fail only. Require explicit approval for production migration, shutdown or reboot.

## Reproduce the isolated prototype

Run `bash tests/herdr-lab.sh` on a Linux desktop with Cargo, Bash, jq, bubblewrap, user namespaces and Herdr Core available. Tested with Core 0.1.23. The script builds `examples/herdr_lab.rs` and runs real Core offline with temporary state and synthetic agents. The harness supplies a private terminal map, schema 1 readiness reports and complete single-page session lists. No plugin hook invokes the example.

The lab checks exact resume arguments and working directories, per-tool restart gating, unavailable storage, a missing directory, a symlink, duplicate requests, a conflicting identity and an interrupted claim. It closes one terminal deliberately, captures intent before stopping Core and checks two recovery cycles. The agents reject extra arguments and flag input. This proves launch coordination only. The next experiment checks the real CLI commands separately.

## Authenticated desktop trial

On 2026-12-13 the operator ran Core 0.1.23, Claude Code 2.1.346 and Codex CLI 0.177.3 in a disposable desktop namespace. The desktop had Codex 0.177.3 installed, distinct from the two BadDong versions. Local sign-in files and packages were read-only. The project path contained a space. Each CLI created one disposable conversation with a harmless marker. The harness retained the IDs privately and ran each resume command directly through Core, then stopped Core and repeated both launches.

Both cycles produced exactly two live terminals. Core reported the expected argument arrays, original working directory and idle state. Both screens contained the marker. Claude retained one user message. Codex retained one task start and one completion. No task replay appeared. Core shutdown here affected only the disposable instance.

This trial used explicit launches and the same temporary home across Core restarts. It did not test automatic ID capture, manager restoration, native OSC recovery, real root on Unraid, a cold boot or remote reconnection. Keep the synthetic controller separate until those boundaries have dedicated tests.
