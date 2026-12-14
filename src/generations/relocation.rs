use super::{
    StorageLease, capture_into, finish_publication, install_prepared, selected, stage_restore,
    synchronize_tree,
};
use crate::{
    domain::{Context, ManagerError, OperationOutcome, Result, StorageChoice, Tool},
    environment::{Environment, private_directory, write_json},
    jobs, storage,
    tools::{self, AgentPersistence},
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};

fn validate_copy(environment: &Environment, tool: Tool, lease: &StorageLease) -> Result<()> {
    let current = selected(environment, lease, tool, "current", true)?.ok_or(
        ManagerError::Rejected("missing_generation", "destination has no committed state"),
    )?;
    if let Some(previous) = selected(environment, lease, tool, "previous", true)?
        && current.1.predecessor_identifier.as_deref() != Some(&previous.1.generation_identifier)
        && current.1.generation_identifier != previous.1.generation_identifier
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "destination recovery selector does not match current state",
        ));
    }
    Ok(())
}

fn copy_store(
    environment: &Environment,
    tool: Tool,
    destination: &str,
    deadline: Instant,
) -> Result<StorageLease> {
    let source = StorageLease::acquire(environment, tool, false)?;
    finish_publication(&source.root())?;
    validate_copy(environment, tool, &source)?;
    let mut required = 64 * 1024 * 1024u64;
    for entry in tools::walk(&source.root())? {
        let metadata = entry
            .symlink_metadata()
            .context("cannot measure stored data")?;
        if metadata.is_file() {
            required = required.saturating_add(metadata.len());
        }
    }
    let parent = storage::parent(environment, destination)?;
    let capacity = rustix::fs::fstatvfs(&parent)
        .map_err(std::io::Error::from)
        .context("cannot measure destination capacity")?;
    if capacity.f_bavail.saturating_mul(capacity.f_frsize) < required {
        return Err(ManagerError::Rejected(
            "insufficient_capacity",
            "destination lacks space for the stored data",
        ));
    }
    let target = StorageLease::open(environment, destination, true, true)?;
    tools::transfer(
        environment,
        &source.root().join("."),
        &target.root().join("."),
        &["/.staging/"],
        deadline,
    )?;
    synchronize_tree(&target.root())?;
    target
        .directory
        .sync_all()
        .context("cannot sync copied storage")?;
    validate_copy(environment, tool, &target)?;
    parent.sync_all().context("cannot sync storage parent")?;
    Ok(target)
}

fn switch_path(
    environment: &Environment,
    tool: Tool,
    destination: &str,
    lease: &StorageLease,
) -> Result<()> {
    let _settings = jobs::lock_file(&environment.path("/run/ai-cli-manager/settings.lock"))?;
    let mut settings = environment.settings()?;
    let verified = StorageLease::open(environment, destination, false, false)?;
    let expected = lease
        .directory
        .metadata()
        .context("cannot inspect copied storage")?;
    let actual = verified
        .directory
        .metadata()
        .context("cannot recheck storage")?;
    if (expected.dev(), expected.ino()) != (actual.dev(), actual.ino()) {
        return Err(ManagerError::Rejected(
            "storage_changed",
            "destination changed before switch",
        ));
    }
    settings.tool_mut(tool).storage_path = Some(destination.to_owned());
    settings.validate()?;
    write_json(
        &environment.path("/boot/config/plugins/ai-cli-manager/settings.json"),
        &settings,
    )
}

fn preserve_live(environment: &Environment, tool: Tool, held: &Path) -> Result<Vec<PathBuf>> {
    let spec = tool.persistence();
    let mut paths = vec![
        environment.path(tool.marker()),
        environment.path(tool.launcher()),
        environment.path(format!("/usr/local/bin/{}", tool.name())),
    ];
    if tool.wrapped() {
        paths.push(
            environment
                .path(tool.launcher())
                .with_file_name(tool.selection_name()),
        );
    }
    if let Some(helper) = tool.adapter().layout.helper_launcher() {
        paths.push(environment.path(helper));
    }
    let home = environment.path("/root");
    paths.push(home.join(spec.state));
    paths.extend(spec.extra_files.iter().map(|relative| home.join(relative)));
    if !Path::new(spec.package).starts_with(spec.state) {
        paths.push(home.join(spec.package));
    }
    let mut moved = Vec::new();
    for path in paths {
        let result = tools::entry_exists(&path).and_then(|exists| {
            if exists {
                fs::rename(&path, held.join(moved.len().to_string()))
                    .context("cannot preserve live installation")?;
            }
            moved.push(path);
            Ok(())
        });
        if let Err(error) = result {
            return Err(error.after_rollback(restore_held(held, &moved)));
        }
    }
    Ok(moved)
}

fn restore_held(held: &Path, moved: &[PathBuf]) -> Result<()> {
    for (index, path) in moved.iter().enumerate().rev() {
        if tools::entry_exists(path)? {
            fs::rename(path, held.join(format!("partial-{index}")))
                .context("cannot isolate partial destination restore")?;
        }
        let original = held.join(index.to_string());
        if tools::entry_exists(&original)? {
            fs::rename(original, path).context("cannot reinstate preserved live files")?;
        }
    }
    Ok(())
}

pub(crate) fn relocate(
    environment: &Environment,
    tool: Tool,
    destination: &str,
    choice: StorageChoice,
    deadline: Instant,
) -> Result<OperationOutcome> {
    let _recovery = crate::sessions::recovery::storage_lock(environment, tool)?;
    let _move_lock = jobs::lock_file(&environment.path("/run/ai-cli-manager/storage.lock"))?;
    let settings = environment.settings()?;
    storage::check_overlap(destination, crate::herdr::STORE)?;
    storage::check_overlap(destination, crate::providers::STORE)?;
    for agent in Tool::ALL {
        storage::check_overlap(destination, settings.storage_path(agent))?;
    }
    if !environment.path(tool.marker()).is_file() {
        return Err(ManagerError::Rejected(
            "initialization_required",
            "restore the source before changing storage",
        ));
    }
    let target = if choice == StorageChoice::Move {
        copy_store(environment, tool, destination, deadline)?
    } else {
        let existing = StorageLease::open(environment, destination, false, false)?;
        if tools::entry_exists(&existing.root().join("publication.json"))? {
            return Err(ManagerError::Rejected(
                "needs_attention",
                "destination has an incomplete save",
            ));
        }
        validate_copy(environment, tool, &existing)?;
        existing
    };
    if choice == StorageChoice::RestoreDestination {
        if tools::active_tool(environment, tool)? {
            return Err(ManagerError::Rejected(
                "busy",
                "close active sessions before restoring another location",
            ));
        }
        let (temporary, manifest, _) =
            stage_restore(environment, tool, &target, false, true, deadline)?;
        super::capture(environment, tool, deadline)?;
        if tools::active_tool(environment, tool)? {
            return Err(ManagerError::Rejected(
                "busy",
                "a session started during the storage change",
            ));
        }
        let parent = environment.path("/root/.ai-cli-manager");
        private_directory(&parent)?;
        let held = tempfile::Builder::new()
            .prefix("before-switch-")
            .tempdir_in(parent)
            .context("cannot reserve original RAM state")?
            .keep();
        crate::credentials::revoke(&target.root())?;
        let moved = preserve_live(environment, tool, &held)?;
        let result = install_prepared(environment, tool, temporary, manifest, false, deadline)
            .and_then(|_| switch_path(environment, tool, destination, &target));
        if let Err(error) = result {
            if environment.settings()?.storage_path(tool) != settings.storage_path(tool) {
                return Err(error);
            }
            return Err(error.after_rollback(restore_held(&held, &moved)));
        }
        super::publish_marker(environment, tool)?;
    } else {
        let saved = capture_into(
            environment,
            tool,
            deadline,
            choice == StorageChoice::Move,
            target,
        )?;
        switch_path(environment, tool, destination, &saved.storage)?;
    }
    Ok(OperationOutcome::persisted(
        json!({"storage_changed":true,"source_preserved":true}),
    ))
}
