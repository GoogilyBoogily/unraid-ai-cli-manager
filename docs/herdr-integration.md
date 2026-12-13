# Herdr recovery plan

Isolated prototype only. Keep Herdr out of the plugin package and its lifecycle hooks until the manager passes server validation. Pilot on BadDong first. DongDaDong needs its own independent state and acceptance run. Desktop and iPhone connect over SSH. No desktop UI, mods or Node runtime belong on Unraid.

## First finding

An isolated Linux namespace with UID 0, scratch home, no systemd user manager and no network reproduced the constraint on 2026-12-12. Herdr Core 0.1.23 started and answered `hc server status`. Its log explicitly disabled OSC 7577 resume for elevated users. [Herdr's startup check](https://github.com/herdrdev/herdr-core/blob/master/crates/herdr-core/src/resume.rs) and [Unix identity check](https://github.com/herdrdev/herdr-core/blob/master/crates/herdr-core/src/platform/unix_resume.rs) explain why. Do not patch out that check. A kept shell alone does not recover a conversation.

Codex [0.177.4](https://github.com/openai/codex/blob/rust-v0.177.4/codex-rs/tui/src/app/terminal_resume.rs) emits signed resume instructions for eligible local threads. They include the original executable and can omit the working directory. No equivalent registration was found in the 0.174.0 TUI source. The installed CLI and daemon have different versions. A newer daemon alone cannot supply this terminal behavior. Claude support remains unproven. Recheck upstream before implementing a controller.

A second isolated probe ran a disposable sleep process with `hc run --bg --name restore-1 --label manager=test --cwd "/root/hello world" -- /bin/sleep 12`. A repeated server start returned the same PID. A duplicate live name failed with `name_taken`. The label filtered `hc ls --all --json` correctly but did not appear in its rows. Stopping Core ended the child. This proves neither CLI recovery nor durable close detection. Use an opaque stable terminal name, a manager label and a private name-to-session map. Capture intent before stopping Core.

## Decisions after manager validation

| Option | Benefit | Cost |
|---|---|---|
| Optional manager component | One owner for service order and the shared shutdown deadline | Couples upgrades and service failures |
| Companion plugin | Independent installs and releases | Needs explicit lifecycle coordination across plugins |
| Standalone service | Small disposable proof of concept | Requires a supervisor, ordered shutdown and independent packaging |

Prototype the public interface in a disposable environment first. Keep the packaging decision open. Root Core grants its clients root shell access. Review [security](https://github.com/herdrdev/herdr-core/blob/master/docs/security.md) and [SSH access](https://github.com/herdrdev/herdr-core/blob/master/docs/machines.md) before authorizing any remote pilot. Use a private local socket and a dedicated HC_SESSION. A non-root Core would need a separate design for accessing root-owned agents. Do not grant a privilege bridge by default.

## Startup and recovery contract

1. Serialize each server's start and stop. Verify the share mount and the selected private storage before touching appdata. Restore Core configuration, identity and recovery records to RAM. Keep only durable state under the proposed /mnt/user/appdata/herdr-core, off flash. Inventory Core's registry format and writer shutdown before choosing a safe snapshot method. Exclude sockets, PIDs, locks and stale launch requests. The manager remains the sole owner of CLI state.
2. Read `ai-cli-manager status --tool all --json`. Require schema 1 and explicit readiness for each required tool. Require enabled, initialized, ready, operational, idle, accepting_sessions, state_ready conversation recovery, current policy and no restart, session warning or damaged index. Check storage and working directory availability again immediately before launch. Missing reports, ambiguous credentials, failed restore or unavailable storage leave recovery pending. Back off and retry without downloading anything. File presence cannot prove sign-in or that a particular transcript exists.
3. Check `hc server status` before starting one supervised Core. Reconcile `hc ls --all --json` before creating terminals and after every ambiguous result. Verify exact command syntax and label visibility against the pilot binary. Start Core once the required tools are ready. Do not let one missing project prevent unrelated sessions from recovering.
4. Page through `ai-cli-manager sessions --tool codex --offset 0 --json` and its Claude equivalent. The manager reports up to 20 rows per page. Its running/interrupted/ended/closed/unconfirmed states cannot establish which terminals Herdr owned or why they stopped. Correlate a managed terminal, CLI process identity, tool, directory and vendor session ID while live. Test whether the hook and Core APIs can establish that mapping reliably. Never infer ownership from the newest conversation or a shared directory.
5. Persist an active set with durable close records and a unique launch claim per tool and session. Reconcile after supervisor crashes, duplicate events and same-boot restarts. Capture intentional closes while running. Only recover confirmed active sessions from the last checkpoint. Skip closed, already running, unmatched and ambiguous records. Distinguish stop-induced SessionEnd events from intentional closure. An unexpected crash can lose changes since the last durable checkpoint. Measure that window.
6. Launch with fixed executable paths and argument arrays, using the exact saved cwd and validated ID. Use `claude --resume ID` or `codex resume ID`. Never execute a stored command string, inject a prompt or replay a task. Verify the resumed ID, cwd and idle prompt. Missing projects stay pending. An invalid ID or authentication failure needs review. Do not open a substitute conversation. Use only one recovery mechanism per terminal.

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
