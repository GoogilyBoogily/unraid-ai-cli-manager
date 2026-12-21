Desktop preview for server review. Don't publish this draft as a supported beta yet.

Unraid displays 0.10.4 as `0000.0010.0004`. The manager installs its three Codex hooks through system policy. Open `/hooks` in a new Codex session to verify them. Existing sessions can keep their previous settings. User hooks retain their own trust decisions.

Unraid displays 0.10.3 as `0000.0010.0003`. Start Herdr Core before granting [recovery permissions](docs/herdr-integration.md#recovery-permissions). Disabling Core clears those permissions. Enabling it clears any stale grants. Routine restarts preserve grants. If setup detects a linked agent home, [review the migration steps](docs/migration.md) before making changes.

Unraid displays 0.10.2 as `0000.0010.0002`. This release protects unsaved conversations when a restore marker disappears, distinguishes cleanup warnings from save failures and preserves fresh install settings across retries. See the [recovery guide](docs/recovery.md) before retrying an interrupted operation.

0.10.0 adds optional [machine overrides](docs/skillshare.md#machine-overrides-for-claude-code-and-codex) for Claude Code and Codex. Disable sync for agents using machine folders before downgrading. Sessions now distinguishes managed stops from interruptions.

0.9.6 runs managed Codex sessions with `--no-daemon`. An idle resume can now be confirmed before the next turn. Verify [Codex recovery](docs/herdr-integration.md) on Unraid before enabling automatic recovery.

0.9.5 opens Sessions directly to recent history. Skillshare has its own tab with one shared installer and separate source and review settings for each agent. Existing sync policies stay in place.

0.9.4 adds restricted dashboard launches, clearer local sign-in status and Codex client tracking. Preserve matching recovery journals before upgrading. Older builds cannot read restricted session records. See [restricted launches](docs/herdr-integration.md#restricted-launches). Close managed terminals before upgrading. The manager restarts idle Core during the upgrade. Clients may need to reconnect.

Core uses private executable RAM under `/root`. If upgrading from before 0.9.2, disable Core first. Review pending sessions before opting in to automatic recovery under Agents. Claude and Codex default to manual recovery.

Run the extracted manager with `preflight --tool all --json` before adoption. The Rust manager saves state through filesystem monitoring, agent hooks and scheduled checks. It validates SQLite snapshots and complete standalone packages, tracks session metadata and reports readiness and pending restarts. Package upgrades verify SHA256 before pausing work.

Existing installations keep saving state. Review the channel and automatic update setting for each agent before enabling vendor downloads. Fresh installations use stable releases. Program rollback preserves user state.

Before publishing, complete docs/server-validation.md, including Codex native update suppression across CLI startup and a running daemon. No vendor executables or private server data are bundled.
