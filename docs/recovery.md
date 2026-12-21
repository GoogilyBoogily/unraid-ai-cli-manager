# Recovery and rollback

Start with `ai-cli-manager status --tool all --json`. Keep diagnostics secret-free. Don't attach CLI homes, auth files, histories, databases, raw installer output, or configuration before-images to public issues.

## Backup or update failed

The first save needs a working installation. Once a validated package is cached, a broken live installation can still save new conversations. Check `last_backup_package_error` in the tool's JSON status. A non-null value means that save used the last validated package.

Missing storage, a missing restore marker or state directory, insufficient space, invalid configuration, database errors and transfer failures still block publication. The prior committed generation remains selected unless publication itself completed. Only a successful publication updates `last-success.json`.

**Cleanup incomplete** means the save succeeded. Check storage permissions and the older generation folders. The manager skips folders whose ownership it can't verify, keeps their cached packages and retries cleanup after the next save. Check `cleanup_warning` in the tool's status. Preserve unrecognized files until you've identified their owner.

**Fresh installation failed** — Check the job's `installation` and `persistence` fields separately. If the program installed but saving state or registering cron failed, fix that error and retry Initialize/Adopt. Leave `fresh-install.json` in the tool's appdata folder. It identifies the selected package so a retry can finish setup without treating it as a pre-existing installation. If the live selection changed, inspect it before retrying.

An update can install successfully while its immediate backup fails. Status then reports installation success separately from persistence failure. Repair storage/capacity and use Backup Now before rebooting. The manager retains previous live packages and restores the old launcher selection when candidate installation or validation fails. It can't roll back a process that's already running.

Unknown manually installed versions don't trigger an automatic downgrade. If their package and state validate, backup/restore can continue. Add a target to a manager release only after the actual server gates pass.

## Incremental saves and recovery

The first save copies the state. Later saves probe the destination for hardlink support. On compatible storage, rsync compares file contents before sharing unchanged files with the preceding generation. SQLite snapshots always get independent files. The capacity check reserves space for a full state copy even when the expected transfer is smaller.

Treat both generations as read-only. Editing a hardlinked file in place can damage both copies. For a separate backup, copy the generations and their referenced package directories to independent storage.

If `current` is missing or fails validation at startup, the manager checks `previous`. A successful fallback leaves a warning in the settings page and preserves the damaged generation for inspection. Check recent conversations, then check the CLI login. The credential-free `authentication.json` records which generation IDs can restore the known login file. A fallback skips that file if it changed, disappeared, or couldn't be confirmed. Offline changes still live only in RAM until a save succeeds.

If neither selector passes validation, the restore stops. Preserve both generations, their manifests, and the package cache before attempting repairs.

During a save the manager tightens loose top-level state file permissions to 0600. If a file needs a permission change and shares an inode with another file, the save stops with `shared_permissions`. Check the other link before changing permissions. Files already at 0600 can remain linked.

Codex files ending in `.sqlite`, `.sqlite3` or `.db` must pass SQLite validation. A non-SQLite file with one of these suffixes blocks the save. Check the file's owner and format before taking action. Preserve suspected damaged databases for recovery.

Format 3 records the database inventory. A missing database invalidates the saved state. Each SQLite snapshot is individually consistent. A save made while an agent is running can capture different files at different times.

## Change storage

Open **Storage usage and location** for the tool. Choose a trusted, private directory under a mounted share or pool, such as `/mnt/cache/appdata/agent-state`. Its parent must exist. Avoid symlinks and overlapping paths, including pool paths that could refer to the same files through a user share. The manager runs stored executables as root. Only use folders you control.

- **Copy to a new folder and switch** requires an unused destination. The manager copies and validates the store, saves live changes and switches the setting. Keep the original folder until you verify recovery. A failed copy can leave a partial folder. Use a new path when retrying.
- **Use an existing folder and save live state there** makes the destination's current state its previous recovery point. Its older recovery point can expire on this save.
- **Replace live state** requires closed sessions. The manager stages the destination, saves live state at the source and keeps the displaced RAM files under `/root/.ai-cli-manager/before-switch-*` until reboot. Allow enough RAM for both installations. If interrupted, check the selected location and preserve those files before retrying.
- Cancel the confirmation to leave the current location alone.

**Measure storage** counts regular file bytes once per inode and shows how many duplicate bytes hardlinks avoid. These logical sizes can differ from disk allocation. The next job clears the report. Measure again before cleanup. Each deletion needs separate confirmation. Removing the previous recovery point leaves one selected generation until the next successful save. Removing legacy data limits rollback. Only unreferenced, manager-owned packages qualify for cleanup.

## Restore conflict

Restore reads only a completed generation. Without a valid boot marker, active processes or unexplained live state require attention. Stop the conflicting session yourself after saving its work, then inspect and preserve the live files. Don't delete RAM state or fabricate a restore marker to bypass the check.

An interrupted restore can retry from the same generation when its journal identifies an unfinished copy and the files already in RAM match the staged files. A completed restore retires its journal before publishing the marker. Journals left by 0.10.1 or earlier can't authorize another copy over live state. Claude JSON merges with live values winning, and histories deduplicate exact lines. Codex databases restore from validated snapshots. External state targets must be restored separately by their owner.

If current is damaged, preserve it and the previous generation before making changes. With manager scheduling disabled and all manager jobs drained, an operator can atomically select the validated predecessor recorded by the current manifest. Validate that generation's manifest, package links, required helpers, and database `quick_check` first. This is a supervised recovery step, not an automatic UI action.

## Export a committed generation to the legacy layout

Don't overwrite the current persistence root. Choose a new private recovery directory on mounted storage and copy from a selected committed generation. These commands only export into a new destination. Substitute a verified generation directory for `GENERATION` and an unused protected path for `EXPORT`.

```bash
umask 077
mountpoint -q /mnt/user || exit 1
GENERATION=/mnt/user/appdata/claude-code/generations/VERIFIED-GENERATION-ID
EXPORT=/mnt/user/appdata/claude-code-legacy-export-UNIQUE
[ ! -e "$EXPORT" ] || exit 1
mkdir -m 700 "$EXPORT"
rsync -a -- "$GENERATION/root/.claude/" "$EXPORT/.claude/"
if [ -e "$GENERATION/root/.claude.json" ]; then cp -p -- "$GENERATION/root/.claude.json" "$EXPORT/.claude.json"; fi
mkdir -m 700 "$EXPORT/bin"
```

Check `format_version` in `manifest.json`. Format 1 stores packages under `GENERATION/root`. For formats 2 and 3, find `package_identifier` in the manifest and use the matching directory under the tool's appdata `packages/` as the package root. Keep that directory with the generation when moving or copying it. Verify the identifier is a single directory name and the package stays inside the managed cache.

For Claude, read the version and relative executable from that generation's manifest. Verify the executable resolves inside the package root, then copy that executable into `$EXPORT/bin/claude` and write its version into `$EXPORT/bin/.version`. Don't execute it through a link into the RAM installation. Preserve executable permissions.

For Codex, use a separate empty export directory and copy `GENERATION/root/.codex/` to `EXPORT/.codex/` with `rsync -a`. For formats 2 and 3, also copy `.codex/packages/` from the package root to `EXPORT/.codex/packages/` with `rsync -a`. The complete `packages/standalone` release tree and relative current selector must be present. Don't export only the `codex` executable. Run SQLite `quick_check` against each exported database and verify package helpers before considering the export usable.

Uninstall removes the managed Codex commands from `/etc/codex/requirements.toml`. Before switching to UserScripts, inspect the exported Claude `settings.json` and any legacy Codex `hooks.json`. Remove only manager-owned `ai-cli-manager __internal signal` commands from the export. Preserve user hooks and review vendor update policy separately. The last saved generation can still contain these commands because uninstall saves before removing live hooks.

Keep the original legacy script references with the export. The retained `legacy-migration-backup` is an additional before-image, not a replacement for exporting the newest committed generation.

After verifying the export, explicitly choose how to replace the legacy persistence root, preserve the manager generations, and re-enable each legacy schedule. Those steps can overwrite data and aren't automated. Don't run legacy backup jobs against the manager's generations layout. Never enable both schedulers for the same tool.

## Uninstall and reinstall

Uninstall stops admissions, drains workers, attempts final backups within 120 seconds, and clears the manager schedule before removing manager package files. It preserves RAM installations, appdata generations, legacy backup, settings, and original scripts. It doesn't silently restart legacy jobs. A drain or final-backup failure aborts removal and needs inspection.

A failed final save leaves live hooks and cron in place. If cron refresh fails during removal, the manager attempts to restore both. Check the registered plugin, the live crontab and `/run/ai-cli-manager/shutdown-errors.json` before retrying. An unfinished maintenance stop can leave admission closed if workers are still alive. Verify every worker has drained and the package is intact before retrying through Plugin Manager. Array shutdown always takes precedence.

Reinstalling retains settings. Existing initialized/enabled tools resume through normal array-start/hot-install handling. Tools never initialized remain inert. The Plugin Manager post-hook restores cron after successful registration.

If a supervisor disappears, the manager attempts a final save for the other tool and reports `descendants_alive`. Treat this as an unconfirmed shutdown. Check `/run/ai-cli-manager/shutdown-errors.json` and verify remaining processes before resuming management or unmounting storage.

A kernel-blocked storage writer may exceed the shutdown budget. The hook reports failure and its supervisor retains the legacy lock. Investigate storage on the actual host before allowing an unmount. Desktop process tests can't establish kernel/FUSE shutdown behavior.
