Desktop preview for server review. Don't publish this draft as a supported beta yet.

Run the extracted manager with `preflight --tool all --json` before adoption. The Rust manager saves state through filesystem monitoring, agent hooks and scheduled checks. It validates SQLite snapshots and complete standalone packages, tracks session metadata and reports readiness and pending restarts. Package upgrades verify SHA256 before pausing work.

The shipped vendor target catalog is intentionally empty. Existing valid installations can be adopted, backed up, and restored. Fresh installs and manager updates remain blocked until reviewed targets are added with server evidence.

Before publishing, complete docs/server-validation.md, including Codex native update suppression across CLI startup and a running daemon. No vendor executables or private server data are bundled.
