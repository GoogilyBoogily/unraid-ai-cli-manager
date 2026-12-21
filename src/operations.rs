use crate::{
    configuration,
    domain::{
        AttemptOutcome, Context, ManagerError, Operation, OperationOutcome, ReleasePolicy, Result,
        SafeFailure, Tool,
    },
    environment::{Environment, private_directory, replace_json},
    generations, process, tools,
};
use serde::Deserialize;
use serde_json::json;
use std::{ffi::OsString, path::Path, time::Instant};

mod daemon;
pub(crate) mod upstream;
struct Target {
    version: String,
}
pub(crate) fn version_numbers(version: &str) -> Option<Vec<u64>> {
    if version.len() > 60
        || version.split('.').any(|part| {
            part.is_empty()
                || !part.bytes().all(|byte| byte.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
        })
    {
        return None;
    }
    let numbers: Option<Vec<_>> = version
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect();
    numbers.filter(|numbers| numbers.len() == 3)
}

fn persist_install(
    environment: &Environment,
    tool: Tool,
    deadline: Instant,
    version: &str,
) -> OperationOutcome {
    match generations::capture_with_live_package(environment, tool, deadline) {
        Ok(generation) => {
            let receipt = generation.storage.root().join("last-update.json");
            let result = generations::timestamp().and_then(|completed_at| {
                replace_json(
                    &receipt,
                    &json!({"version":version,"completed_at":completed_at}),
                )
            });
            match result {
                Ok(()) => OperationOutcome {
                    installation: AttemptOutcome::Succeeded,
                    persistence: AttemptOutcome::Succeeded,
                    details: json!({"version":version}),
                    failure: None,
                },
                Err(error) => OperationOutcome {
                    installation: AttemptOutcome::Succeeded,
                    persistence: AttemptOutcome::Failed,
                    details: json!({"version":version}),
                    failure: Some(SafeFailure::from(&error)),
                },
            }
        }
        Err(error) => OperationOutcome {
            installation: AttemptOutcome::Succeeded,
            persistence: AttemptOutcome::Failed,
            details: json!({"version":version}),
            failure: Some(SafeFailure::from(&error)),
        },
    }
}

fn install_candidate(
    environment: &Environment,
    tool: Tool,
    target: &Target,
    deadline: Instant,
) -> Result<(tools::PackageSelection, bool)> {
    let staging_parent = environment.path("/root/.ai-cli-manager/install");
    private_directory(&staging_parent)?;
    let staging = tempfile::tempdir_in(staging_parent).context("cannot stage vendor installer")?;
    let home = staging.path().join("home");
    private_directory(&home)?;
    upstream::capacity(environment, tool)?;
    upstream::stage(environment, tool, &target.version, &home, deadline)?;
    let selection = tools::inspect_root(&home, tool)?;
    if selection.version != target.version {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "installer selected an unexpected version",
        ));
    }
    publish_candidate(environment, tool, &home, selection, deadline)
}

fn publish_candidate(
    environment: &Environment,
    tool: Tool,
    home: &Path,
    selection: tools::PackageSelection,
    deadline: Instant,
) -> Result<(tools::PackageSelection, bool)> {
    tools::probe_version(environment, home, &selection, deadline)?;
    let live = environment.path("/root");
    let release = tool
        .adapter()
        .layout
        .release(&selection.relative_executable)?;
    let destination = live.join(release);
    let mut directory = live.clone();
    for component in release.parent().expect("release parent").iter() {
        directory.push(component);
        if tools::entry_exists(&directory)? {
            if !directory
                .symlink_metadata()
                .context("cannot inspect release parent")?
                .is_dir()
            {
                return Err(ManagerError::Rejected(
                    "unsafe_path",
                    "release parent must be local",
                ));
            }
        } else {
            private_directory(&directory)?;
        }
    }
    let exists = tools::entry_exists(&destination)?;
    if exists {
        upstream::verify_existing(&home.join(release), &destination)?;
        tools::validate_package(&live, tool, &selection)?;
        tools::probe_version(environment, &live, &selection, deadline)?;
    } else {
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            home.join(release),
            rustix::fs::CWD,
            &destination,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(std::io::Error::from)
        .context("cannot publish staged vendor release")?;
    }
    tools::validate_payload(&live, &live, tool, &selection)?;
    Ok((selection, !exists))
}

fn deferred_path(environment: &Environment, tool: Tool) -> std::path::PathBuf {
    environment.path(format!("/run/ai-cli-manager/{}-deferred.json", tool.name()))
}

pub(crate) fn clear_deferred(environment: &Environment, tool: Tool) -> Result<()> {
    let path = deferred_path(environment, tool);
    if tools::entry_exists(&path)? {
        std::fs::remove_file(path).context("cannot cancel deferred update")?;
    }
    Ok(())
}

pub(crate) fn schedule_update(environment: &Environment, tool: Tool) -> Result<serde_json::Value> {
    match crate::jobs::scheduled(environment, tool, Operation::ScheduledUpdate) {
        Err(ManagerError::Rejected("busy", _)) => {
            let settings = environment.settings()?;
            let selected = settings.tool(tool);
            if !selected.enabled
                || !selected.upstream_enabled
                || !selected.automatic_updates
                || !selected.initialized
            {
                return Ok(json!({"skipped":"disabled"}));
            }
            crate::environment::write_json(
                &deferred_path(environment, tool),
                &json!({"reason":"busy"}),
            )?;
            Ok(json!({"deferred":true}))
        }
        result => result,
    }
}

pub(crate) fn daemon_manifest(
    environment: &Environment,
    tool: Tool,
    executable: &Path,
) -> Option<&'static str> {
    tool.adapter()
        .daemon
        .as_ref()
        .filter(|daemon| executable.starts_with(environment.path(daemon.root)))
        .map(|daemon| daemon.manifest)
}

fn active_sessions(environment: &Environment, tool: Tool) -> Result<bool> {
    Ok(tools::running_processes(environment, tool)?
        .iter()
        .any(|(_, executable)| daemon_manifest(environment, tool, executable).is_none()))
}

pub(crate) fn retry_deferred(environment: &Environment, tool: Tool) -> Result<()> {
    if !tools::entry_exists(&deferred_path(environment, tool))?
        || crate::jobs::active(environment, tool)?
    {
        return Ok(());
    }
    let settings = environment.settings()?;
    let selected = settings.tool(tool);
    if !selected.enabled || !selected.automatic_updates {
        return clear_deferred(environment, tool);
    }
    if !environment.path(tool.marker()).is_file()
        || !crate::storage::available(environment, settings.storage_path(tool))?
    {
        return Ok(());
    }
    if !tool.adapter().wait_for_idle(selected.defer_while_active)
        || !active_sessions(environment, tool)?
    {
        schedule_update(environment, tool)?;
    }
    Ok(())
}

fn defer_update(
    environment: &Environment,
    tool: Tool,
    automatic: bool,
    target: &Target,
) -> Result<OperationOutcome> {
    if automatic {
        crate::environment::write_json(
            &deferred_path(environment, tool),
            &json!({"version":target.version}),
        )?;
        return Ok(OperationOutcome::unchanged(
            json!({"deferred":true,"version":target.version}),
        ));
    }
    Err(ManagerError::Rejected(
        "sessions_active",
        "finish active sessions before switching versions",
    ))
}

fn update(
    operation: &Operation,
    environment: &Environment,
    tool: Tool,
    deadline: Instant,
) -> Result<OperationOutcome> {
    if !crate::storage::available(environment, environment.settings()?.storage_path(tool))? {
        return Err(ManagerError::Rejected(
            "waiting_for_storage",
            "user shares are not mounted",
        ));
    }
    if !environment.path(tool.marker()).is_file() {
        return Err(ManagerError::Rejected(
            "initialization_required",
            "restore marker is missing; refusing update",
        ));
    }
    let automatic = *operation == Operation::ScheduledUpdate;
    let settings = environment.settings()?;
    let selected = settings.tool(tool);
    if automatic && (!selected.initialized || !selected.enabled || !selected.automatic_updates) {
        clear_deferred(environment, tool)?;
        return Ok(OperationOutcome::unchanged(json!({"skipped":"disabled"})));
    }
    let current = tools::inspect_live(environment, tool)?;
    let rollback = matches!(operation, Operation::Rollback { .. });
    if !rollback && !selected.upstream_enabled {
        clear_deferred(environment, tool)?;
        if automatic {
            return Ok(OperationOutcome::unchanged(
                json!({"skipped":"review_required"}),
            ));
        }
        return Err(ManagerError::Rejected(
            "review_required",
            "review upstream update settings first",
        ));
    }
    let target = Target {
        version: if let Operation::Rollback { version } = operation {
            version.clone()
        } else {
            upstream::resolve(environment, tool, &selected.release_policy, deadline)?
        },
    };
    let installed = version_numbers(&current.version).ok_or(ManagerError::Rejected(
        "needs_attention",
        "installed version cannot be safely ordered; refusing automatic replacement",
    ))?;
    let restore = rollback || matches!(operation, Operation::RestoreVersion { .. });
    if let Operation::RestoreVersion { version } = operation
        && *version != target.version
    {
        return Err(ManagerError::Rejected(
            "target_changed",
            "review the current configured version again",
        ));
    }
    let desired = version_numbers(&target.version).expect("target validated");
    if installed == desired || (!restore && installed > desired) {
        clear_deferred(environment, tool)?;
        return Ok(OperationOutcome::unchanged(
            json!({"version":current.version,"reason":"same_or_newer_version"}),
        ));
    }
    let wait_for_idle = restore || tool.adapter().wait_for_idle(selected.defer_while_active);
    if wait_for_idle && active_sessions(environment, tool)? {
        return defer_update(environment, tool, automatic, &target);
    }
    if automatic {
        clear_deferred(environment, tool)?;
    }
    let storage = generations::StorageLease::acquire(environment, tool, true)?;
    let root = storage.root();
    let mut updates = generations::Updates::read(&root)?;
    if automatic && updates.failed.as_ref() == Some(&target.version) {
        return Ok(OperationOutcome::unchanged(
            json!({"skipped":"failed_release","version":target.version}),
        ));
    }
    if !rollback && updates.full() {
        return Err(ManagerError::Rejected(
            "acceptance_required",
            "accept the current saved release before another update",
        ));
    }
    let previous = generations::capture_with_live_package(environment, tool, deadline)?;
    if previous.manifest.package != current {
        return Err(ManagerError::Rejected(
            "selection_changed",
            "review current release before updating",
        ));
    }
    let (candidate, created) = if rollback {
        let (source, selection) = updates.rollback(&root, tool, &target.version)?;
        let stage =
            tempfile::tempdir_in(environment.path("/root")).context("cannot stage rollback")?;
        tools::copy_package(
            environment,
            tool,
            &source,
            stage.path(),
            &selection,
            deadline,
        )?;
        publish_candidate(environment, tool, stage.path(), selection, deadline)?
    } else {
        match install_candidate(environment, tool, &target, deadline) {
            Ok(candidate) => candidate,
            Err(error)
                if matches!(
                    error.code(),
                    "invalid_release" | "integrity_failed" | "invalid_package"
                ) =>
            {
                updates.failed = Some(target.version);
                return Err(error.after_rollback(updates.save(&root)));
            }
            Err(error) => return Err(error),
        }
    };
    if created {
        updates.own(&candidate.version, false);
        updates.save(&root)?;
    }
    if tools::inspect_live(environment, tool)? != current {
        return Err(ManagerError::Rejected(
            "selection_changed",
            "live version changed during download; retry after reviewing the installation",
        ));
    }
    let latest = environment.settings()?;
    if latest.tool(tool) != selected {
        return Err(ManagerError::Rejected(
            "target_changed",
            "tool settings changed during download; review and retry",
        ));
    }
    let daemon = daemon::Switch::prepare(environment, tool, &candidate, deadline)?;
    if daemon.as_ref().is_some_and(|d| d.created) {
        updates.own(&candidate.version, true);
        updates.save(&root)?;
    }
    let policy = configuration::plan_policy(environment, tool, false, latest.tool(tool).enabled)?;
    if wait_for_idle && active_sessions(environment, tool)? {
        return defer_update(environment, tool, automatic, &target);
    }
    if tools::inspect_live(environment, tool)? != current {
        return Err(ManagerError::Rejected(
            "selection_changed",
            "live version changed while staging the daemon",
        ));
    }
    let mut prepared = updates.clone();
    prepared.prepare(&previous.manifest, &candidate.version, rollback)?;
    prepared.save(&root)?;
    if let Err(error) = configuration::apply_policy(environment, &policy) {
        return Err(error
            .after_rollback(configuration::rollback_policy(environment, &policy))
            .after_rollback(updates.save(&root)));
    }
    let result = (|| {
        tools::install_launchers(environment, tool, &candidate)?;
        if tools::inspect_live(environment, tool)? != candidate {
            return Err(ManagerError::Rejected(
                "invalid_package",
                "launcher selection failed",
            ));
        }
        if let Some(switch) = &daemon {
            switch.select(false)?;
        }
        configuration::record_policy(environment, tool)
    })();
    if let Err(error) = result {
        let daemon_result = daemon.as_ref().map_or(Ok(()), |switch| switch.select(true));
        let launchers = tools::install_launchers(environment, tool, &current);
        let settings = configuration::rollback_policy(environment, &policy);
        updates.failed = Some(candidate.version);
        let journal = if launchers.is_ok() {
            updates.save(&root)
        } else {
            Ok(())
        };
        return Err(error
            .after_rollback(daemon_result)
            .after_rollback(launchers)
            .after_rollback(settings)
            .after_rollback(journal));
    }
    let cleanup = prepared.retire(environment, tool, &root, &candidate);
    let mut outcome = persist_install(environment, tool, deadline, &candidate.version);
    if let Err(error) = cleanup {
        outcome.details["cleanup_error"] = json!(error.code());
        outcome
            .failure
            .get_or_insert_with(|| SafeFailure::from(&error));
    }
    if let Err(error) = clear_deferred(environment, tool) {
        outcome.details["deferred_cleanup_error"] = json!(error.code());
        outcome
            .failure
            .get_or_insert_with(|| SafeFailure::from(&error));
    }
    Ok(outcome)
}

pub(crate) fn initialize(
    environment: &Environment,
    tool: Tool,
    consent: bool,
    deadline: Instant,
) -> Result<OperationOutcome> {
    if !crate::storage::available(environment, environment.settings()?.storage_path(tool))? {
        return Err(ManagerError::Rejected(
            "waiting_for_storage",
            "user shares are not mounted",
        ));
    }
    tools::check_state_directory(environment, tool)?;
    let launcher = environment.path(tool.launcher());
    let launcher_present = tools::entry_exists(&launcher)?;
    let store = environment.path(environment.settings()?.storage_path(tool));
    if !launcher_present
        && (tools::entry_exists(&store.join("current"))?
            || tools::entry_exists(&store.join("previous"))?
            || tools::entry_exists(&store.join("last-success.json"))?)
    {
        if crate::migration::inspect(environment, tool)? == "matched" {
            return Err(ManagerError::Rejected(
                "needs_attention",
                "legacy takeover requires a restored live installation",
            ));
        }
        generations::restore(environment, tool, deadline)?;
    }
    let install = !launcher_present && !launcher.exists();
    let pending = "fresh-install.json";
    let retry = if !install && tools::entry_exists(&store.join(pending))? {
        let storage = generations::StorageLease::acquire(environment, tool, false)?;
        let path = storage.root().join(pending);
        if !path
            .symlink_metadata()
            .context("cannot inspect initialization receipt")?
            .is_file()
        {
            return Err(ManagerError::Rejected(
                "needs_attention",
                "invalid initialization receipt",
            ));
        }
        Some(serde_json::from_slice::<tools::PackageSelection>(
            &std::fs::read(path).context("cannot read initialization receipt")?,
        )?)
    } else {
        None
    };
    let fresh = install || retry.is_some();
    if !install
        && !environment.path(tool.marker()).is_file()
        && tools::active_tool(environment, tool)?
    {
        return Err(ManagerError::Rejected(
            "needs_attention",
            "active sessions have no valid initialization marker",
        ));
    }
    if !install {
        let live = tools::inspect_live(environment, tool)?;
        if retry.as_ref().is_some_and(|expected| expected != &live) {
            return Err(ManagerError::Rejected(
                "selection_changed",
                "live installation differs from unfinished setup",
            ));
        }
    }
    let fresh_target = if install {
        Some(Target {
            version: upstream::resolve(
                environment,
                tool,
                &environment.settings()?.tool(tool).release_policy,
                deadline,
            )?,
        })
    } else {
        None
    };
    let policy = configuration::plan_policy(environment, tool, fresh && consent, true)?;
    let before = environment.settings()?;
    let mut migration = crate::migration::begin(environment, tool, &policy)?;
    let mut outcome = OperationOutcome::unchanged(json!({}));
    let result: Result<()> = (|| {
        configuration::apply_policy(environment, &policy)?;
        if let Some(selected) = &fresh_target {
            outcome.installation = AttemptOutcome::Failed;
            let (package, created) = install_candidate(environment, tool, selected, deadline)?;
            if tools::active_tool(environment, tool)?
                || tools::entry_exists(&environment.path(tool.launcher()))?
            {
                return Err(ManagerError::Rejected(
                    "selection_changed",
                    "live installation appeared during setup",
                ));
            }
            // Keep the selected version across a failed save or registration, even
            // if the next Initialize has to restore the saved package after reboot.
            let storage = generations::StorageLease::acquire(environment, tool, true)?;
            if created {
                let mut updates = generations::Updates::read(&storage.root())?;
                updates.own(&package.version, false);
                updates.save(&storage.root())?;
            }
            replace_json(&storage.root().join(pending), &package)?;
            tools::install_launchers(environment, tool, &package)?;
            outcome.installation = AttemptOutcome::Succeeded;
        }
        outcome.persistence = AttemptOutcome::Failed;
        let generation = generations::capture_with_live_package(environment, tool, deadline)?;
        outcome.persistence = AttemptOutcome::Succeeded;
        outcome.details =
            json!({"generation_identifier":generation.manifest.generation_identifier});
        if let Some(transaction) = &mut migration {
            transaction.disable(environment)?;
        }
        configuration::activate(environment, tool, fresh)?;
        configuration::record_policy(environment, tool)?;
        if let Some(transaction) = &mut migration {
            transaction.commit(environment)?;
        }
        crate::unraid::reconcile_cron(environment)?;
        crate::environment::write_bytes(
            &environment.path(tool.marker()),
            b"ai-cli-manager initialized\n",
        )?;
        if fresh {
            std::fs::remove_file(generation.storage.root().join(pending))
                .context("cannot retire initialization receipt")?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let rollback = (|| {
            if let Some(transaction) = &mut migration {
                transaction.rollback(environment)?;
            }
            configuration::restore_tool_settings(environment, tool, before.tool(tool))?;
            configuration::rollback_policy(environment, &policy)?;
            crate::unraid::reconcile_cron(environment)
        })();
        let error = error.after_rollback(rollback);
        if error.code() == "cancelled" {
            return Err(error);
        }
        outcome.failure = Some(SafeFailure::from(&error));
    }
    Ok(outcome)
}

pub(crate) fn execute(
    environment: &Environment,
    tool: Tool,
    operation: Operation,
    consent: bool,
    deadline: Instant,
) -> Result<OperationOutcome> {
    match operation {
        Operation::Usage => generations::usage(environment, tool),
        Operation::Cleanup { kind, identifier } => {
            generations::cleanup(environment, tool, kind, &identifier)
        }
        Operation::Storage {
            destination,
            choice,
        } => generations::relocate(environment, tool, &destination, choice, deadline),
        Operation::Initialize => initialize(environment, tool, consent, deadline),
        Operation::Install
        | Operation::Update
        | Operation::ScheduledUpdate
        | Operation::Rollback { .. }
        | Operation::RestoreVersion { .. } => update(&operation, environment, tool, deadline),
        Operation::AcceptVersion { version } => generations::accept(environment, tool, &version),
        Operation::Backup => {
            let generation = generations::capture(environment, tool, deadline)?;
            Ok(OperationOutcome::persisted(
                json!({"generation_identifier":generation.manifest.generation_identifier,"live_package_error":generation.manifest.live_package_error}),
            ))
        }
        Operation::Restore => generations::restore(environment, tool, deadline),
        #[cfg(feature = "test-support")]
        Operation::Probe => {
            process::run_checked(environment, "probe", &[], deadline)?;
            Ok(OperationOutcome::unchanged(json!({})))
        }
    }
}

mod status;
pub(crate) use status::status;
