# Changelog

## 0.10.4 — Development

- Install the three Codex save and session hooks as managed commands. Preserve user hooks and their trust decisions.
- Remove managed hooks when disabling Codex or uninstalling. Show whether the monitor has received a signal this boot.

## 0.10.3 — Development

- Require a ready Herdr Core and an enabled, initialized agent before granting automatic recovery. Keep session history available offline.
- Clear recovery permissions when explicitly disabling or enabling Core. Routine restarts preserve them.
- Identify linked agent homes before setup and leave their targets untouched.

## 0.10.2 — Development

- Protect newer live conversations when a restore marker goes missing.
- Report cleanup problems separately after a save succeeds. Keep pruning older generations whose ownership can be verified.
- Keep fresh install settings on retry and report installation and state saves separately.

## 0.10.1 — Development

- Pad plugin versions so Unraid recognizes upgrades when a version component gains a digit.

## 0.10.0 — Development

- Select an optional machine folder for shared Claude Code and Codex skills and instructions.
- Show intentionally stopped sessions as closed when the recovery record matches the interrupted process.

## 0.9.6 — Development

- Launch managed Codex sessions with `--no-daemon` and confirm idle resumes using the conversation writer lock and open transcript when the hook is delayed.
- Treat a process that exits during a Linux status read as gone so cancellation can finish normally.

## 0.9.5 — Development

- Show session history immediately and group launch options under New session.
- Move Skillshare to its own tab. Install the CLI once and reuse a saved source with separate approval for each agent.

## 0.9.4 — Development

- Simplify the Unraid overview and group agent settings, session details and storage actions.
- Offer Claude plan mode and Codex read-only mode for dashboard launches and retain those choices on recovery.
- Report local sign-in evidence separately from state readiness. Avoid treating a shared Codex daemon as a running conversation.
- Before downgrading, read the [recovery journal compatibility notes](docs/herdr-integration.md#restricted-launches).

## 0.9.3 — Development

- Fix a hang in the Herdr SSH connector when a client waits for a reply while keeping its input stream open. Verify two requests over the same connection.

## 0.9.2 — Development

- Run Herdr Core from private RAM under `/root` so startup works with a non-executable `/run`. Disable older Core instances before upgrading. Re-enable Core after the upgrade.

## 0.9.1 — Development

- Require per-agent permission for automatic Herdr recovery. After upgrading, review pending sessions and opt in under **Agents** to restore automatic recovery for Claude Code or Codex. Manual launches still work. Existing Pi and OpenCode permissions carry over.
- Before downgrading, follow the [recovery permission instructions](docs/herdr-integration.md#recovery-permissions).

## 0.9.0 — Distribution candidate

- Compare independent builds and record tool versions, source commit and digests.
- Stage Development privately. Verify Beta and Stable against the same reviewed package before publication.
- Keep live acceptance and Community Applications submission separate from desktop checks.

## 0.8.0 — Dashboard and sessions

- Separate agent settings, sessions and Herdr controls. Find Skillshare under Settings.
- Launch native sessions in Herdr, group or rename records and confirm recovery decisions. Stop only a verified manager-owned terminal.
- Filter alerts by severity, configure repeat timing and opt into session recovery summaries.

## 0.7.0 — Skillshare

- Install the optional pinned Skillshare CLI and trust a mounted source separately for each agent.
- Pull after restore and hourly, or choose manual sync. Review exact revisions, resolve local changes and roll back managed files.
- Keep project settings, MCP servers, agent hooks and extensions outside synchronization.

## 0.6.0 — Providers and authentication

- Assign endpoints and models per agent. Use `ai-cli-manager launch` to select an assignment.
- Queue a state save after native sign-in or logout. Require sign-in when recovered credentials cannot be confirmed.
- Optionally encrypt new native credential saves and individual provider keys. OpenCode stores credentials and conversations together, so the entire database needs the key.

## 0.5.0 — OpenCode and Pi

- Add optional OpenCode and Pi Coding Agent installations, state saves, update channels, terminal authentication guidance and exact session checks.
- Require separate consent before Herdr can resume either agent as root. Existing agent settings remain in effect.

## 0.4.0 — Session recovery

- Track interactive sessions in private per-agent journals. With Core enabled, automatically attempt exact recovery of eligible interrupted sessions. Keep uncertain sessions for review.
- Add confirmed recovery dismissal and project remapping. Capture intent before stopping managed terminals. Live validation remains pending.

## 0.3.0 — Optional Herdr Core

- Add confirmed installation and disable controls for Core 0.1.23. Default to disabled. Keep the local socket private and restore saved identity offline.
- Wait for enabled agents before startup. Refuse disable and maintenance while terminals are active. Session recovery remains pending.

## 0.2.0 — Signed upstream releases

- Existing installations keep saving state. Review the channel and automatic update setting for each agent before enabling vendor downloads. Fresh installations use stable releases. Program rollback preserves user state.
- Verify Claude manifests and Codex Sigstore bundles. Reserve RAM and storage for saves. Protect pending recovery points until acceptance.

## 0.1.6 — AI Agent Manager

- Rename the Settings page and notification labels. Update filters matching the old display name. Plugin paths and executable names stay the same.
- Report adapter capabilities in schema 1 status. Keep the existing Claude and Codex release policies.

## 0.1.5 — Claude pilot targets

- Enable Claude Code 2.1.332 on the stable channel and 2.1.346 for highest verified. Check automatic update settings before upgrading. Codex stays gated.

## 0.1.4 — Updater validation

- Disable unattended Codex daemon updates while preserving manual commands. Existing pilots may need to review and reapply Codex policy.
- Require the reviewed script SHA256 on catalog targets. Check the active launcher after a switch and withhold verified status during pending restarts.
- Keep vendor releases gated on Unraid validation. Document the isolated updater results and Herdr recovery plan.

## 0.1.3 — Pilot dashboard

- Show readiness, monitoring, restart status, installed versions and last saves together. Stack tools on narrow screens.
- Keep warnings visible when technical details are collapsed. Show Initialize/Adopt for setup and recovery.

## 0.1.2 — Unraid pilot

- Show one AI CLI Manager icon under Settings → User Utilities. Open the dashboard on its own page.
- Ignore SQLite shared-memory events and WAL closes that occur during state saves. Keep watching WAL writes.
- Protect top-level live configuration, credentials, histories and SQLite files during saves.

## 0.1.1 — Unraid pilot

- Run Unraid's `update_cron` script through Bash on installation, settings changes, migration and uninstall.
- Wait for overlapping startup and registration cron refreshes within a bounded deadline.

## 0.1.0 — desktop preview

- Rust backend and Rust fixture tests for persistence, updates, migration, concurrency, and lifecycle handling.
- State saves triggered by filesystem changes, agent hooks and a periodic fallback.
- Immutable generations, separate package storage, complete Codex helpers, SQLite online saves and private permissions.
- Read-only adoption preflight, migration conflict checks and exact rollback of duplicate cron entries.
- Verify the package before pausing work. Keep package maintenance separate from array shutdown.
- Session metadata, readiness and restart reporting, storage controls and per-tool save profiles.
- Explicit independent adoption of the reviewed Claude Code and Codex UserScripts.
- Native settings, tracked background jobs, secret-free status, and failure notifications.
- Static-musl Slackware package, SHA256 plugin manifest, CI, and manual draft release workflow.

Actual Unraid testing and Codex native updater OFF verification remain release gates. The shipped approved vendor catalog is empty.
