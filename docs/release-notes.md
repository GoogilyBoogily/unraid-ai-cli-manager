Desktop preview for server review. Don't publish this draft as a supported beta yet.

Core uses private executable RAM under `/root`. Close managed terminals and disable older Core instances before upgrading. Review pending sessions before opting in to automatic recovery under Agents. Claude and Codex default to manual recovery.

Run the extracted manager with `preflight --tool all --json` before adoption. The Rust manager saves state through filesystem monitoring, agent hooks and scheduled checks. It validates SQLite snapshots and complete standalone packages, tracks session metadata and reports readiness and pending restarts. Package upgrades verify SHA256 before pausing work.

Existing installations keep saving state. Review the channel and automatic update setting for each agent before enabling vendor downloads. Fresh installations use stable releases. Program rollback preserves user state.

Before publishing, complete docs/server-validation.md, including Codex native update suppression across CLI startup and a running daemon. No vendor executables or private server data are bundled.
