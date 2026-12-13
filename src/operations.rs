use crate::{
    configuration,
    domain::{
        AttemptOutcome, Context, ManagerError, Operation, OperationOutcome, ReleasePolicy, Result,
        SafeFailure, Tool,
    },
    environment::{Environment, private_directory, replace_json},
    generations, process, tools,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    ffi::OsString,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    pub(crate) version: String,
    pub(crate) server_verified: bool,
    installer_sha256: String,
    #[serde(default)]
    pub(crate) latest_stable: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    claude: Option<Target>,
    codex: Option<Target>,
    #[serde(default)]
    additional_claude: Vec<Target>,
    #[serde(default)]
    additional_codex: Vec<Target>,
}

fn releases(environment: &Environment, tool: Tool) -> Result<Vec<Target>> {
    let bytes = include_bytes!("../packaging/approved-versions.json").to_vec();
    #[cfg(feature = "test-support")]
    let mut bytes = bytes;
    #[cfg(feature = "test-support")]
    if environment.fixture
        && let Some(fixture) = configuration::read_optional(
            &environment.path("/boot/config/plugins/ai-cli-manager/test-approved-versions.json"),
        )?
    {
        bytes = fixture;
    }
    #[cfg(not(feature = "test-support"))]
    let _ = environment;
    let catalog: Catalog = serde_json::from_slice(&bytes)?;
    let (first, mut entries) = match tool {
        Tool::Claude => (catalog.claude, catalog.additional_claude),
        Tool::Codex => (catalog.codex, catalog.additional_codex),
    };
    entries.extend(first);
    if entries.iter().any(|entry| {
        version_numbers(&entry.version).is_none()
            || entry.installer_sha256.len() != 64
            || !entry
                .installer_sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }) {
        return Err(ManagerError::Rejected(
            "invalid_catalog",
            "target requires a stable numeric version and lowercase installer SHA256",
        ));
    }
    entries.retain(|entry| entry.server_verified);
    entries.sort_by_key(|entry| version_numbers(&entry.version));
    if entries
        .windows(2)
        .any(|pair| pair[0].version == pair[1].version)
    {
        return Err(ManagerError::Rejected(
            "invalid_catalog",
            "duplicate approved release",
        ));
    }
    Ok(entries)
}

fn configured(entries: &[Target], policy: &ReleasePolicy) -> Option<Target> {
    match policy {
        ReleasePolicy::LatestStable => entries
            .iter()
            .rev()
            .find(|entry| entry.latest_stable)
            .or_else(|| entries.last()),
        ReleasePolicy::VerifiedOnly => entries.last(),
        ReleasePolicy::Pinned(version) => entries.iter().find(|entry| entry.version == *version),
    }
    .cloned()
}

pub(crate) fn target(environment: &Environment, tool: Tool) -> Result<Option<Target>> {
    Ok(configured(
        &releases(environment, tool)?,
        &environment.settings()?.tool(tool).release_policy,
    ))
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
) -> Result<tools::PackageSelection> {
    let staging_parent = environment.path("/root/.ai-cli-manager/install");
    private_directory(&staging_parent)?;
    let staging = tempfile::tempdir_in(staging_parent).context("cannot stage vendor installer")?;
    let home = staging.path().join("home");
    private_directory(&home)?;
    let installer = staging.path().join("installer.sh");
    let url = match tool {
        Tool::Claude => "https://claude.ai/install.sh",
        Tool::Codex => "https://chatgpt.com/codex/install.sh",
    };
    let download: Vec<OsString> = [
        "--disable",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "5",
        "--fail",
        "--location",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
        "10",
        "--max-time",
        "60",
        "--output",
    ]
    .into_iter()
    .map(OsString::from)
    .chain([installer.as_os_str().to_os_string(), OsString::from(url)])
    .collect();
    process::run_checked(
        environment,
        "curl",
        &download,
        deadline.min(Instant::now() + Duration::from_secs(65)),
    )?;
    let digest = process::run_checked(
        environment,
        "sha256sum",
        &[installer.as_os_str().to_owned()],
        deadline,
    )?;
    if digest.split(u8::is_ascii_whitespace).next() != Some(target.installer_sha256.as_bytes()) {
        return Err(ManagerError::Rejected(
            "installer_changed",
            "vendor installer differs from the reviewed script; check for a manager release",
        ));
    }
    let mut arguments = vec![installer.as_os_str().to_os_string()];
    if tool == Tool::Codex {
        arguments.push(OsString::from("--release"));
    }
    arguments.push(OsString::from(&target.version));
    let output = process::run_path(
        environment,
        &environment.program(if tool == Tool::Claude { "bash" } else { "sh" })?,
        &arguments,
        deadline,
        None,
        Some(&home),
    )?;
    if !output.success {
        return Err(ManagerError::Rejected(
            "installer_failed",
            "official vendor installer failed; live selection was retained",
        ));
    }
    let selection = tools::inspect_root(&home, tool)?;
    if selection.version != target.version {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "installer selected an unexpected version",
        ));
    }
    tools::probe_version(environment, &home, &selection, deadline)?;
    let live = environment.path("/root");
    let release = match tool {
        Tool::Claude => selection.relative_executable.as_path(),
        Tool::Codex => selection
            .relative_executable
            .parent()
            .and_then(Path::parent)
            .ok_or(ManagerError::Rejected(
                "invalid_package",
                "missing release directory",
            ))?,
    };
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
    if tools::entry_exists(&destination)? {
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
    Ok(selection)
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
            if !selected.enabled || !selected.automatic_updates || !selected.initialized {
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

fn is_daemon(environment: &Environment, tool: Tool, executable: &Path) -> bool {
    tool == Tool::Codex
        && executable.starts_with(environment.path("/root/.codex/packages/app-server-daemon"))
}

fn active_sessions(environment: &Environment, tool: Tool) -> Result<bool> {
    Ok(tools::running_processes(environment, tool)?
        .iter()
        .any(|(_, executable)| !is_daemon(environment, tool, executable)))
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
    if (tool == Tool::Claude && !selected.defer_while_active)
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
    if automatic && (!selected.enabled || !selected.automatic_updates) {
        clear_deferred(environment, tool)?;
        return Ok(OperationOutcome::unchanged(json!({"skipped":"disabled"})));
    }
    let current = tools::inspect_live(environment, tool)?;
    let target = target(environment, tool)?.ok_or(ManagerError::Rejected(
        "unapproved_target",
        "no server-validated vendor target is approved for this manager release",
    ))?;
    let installed = version_numbers(&current.version).ok_or(ManagerError::Rejected(
        "needs_attention",
        "installed version cannot be safely ordered; refusing automatic replacement",
    ))?;
    let restore = matches!(operation, Operation::RestoreVersion { .. });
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
    let wait_for_idle = restore || selected.defer_while_active || tool == Tool::Codex;
    if wait_for_idle && active_sessions(environment, tool)? {
        return defer_update(environment, tool, automatic, &target);
    }
    if automatic {
        clear_deferred(environment, tool)?;
    }
    let _previous = generations::capture_with_live_package(environment, tool, deadline)?;
    let candidate = install_candidate(environment, tool, &target, deadline)?;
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
    let policy = configuration::plan_policy(environment, tool, false)?;
    if wait_for_idle && active_sessions(environment, tool)? {
        return defer_update(environment, tool, automatic, &target);
    }
    if let Err(error) = configuration::apply_policy(environment, &policy) {
        return Err(error.after_rollback(configuration::rollback_policy(environment, &policy)));
    }
    let result = (|| {
        tools::install_launchers(environment, tool, &candidate)?;
        configuration::record_policy(environment, tool)
    })();
    if let Err(error) = result {
        let launchers = tools::install_launchers(environment, tool, &current);
        let settings = configuration::rollback_policy(environment, &policy);
        return Err(error.after_rollback(launchers).after_rollback(settings));
    }
    let mut outcome = persist_install(environment, tool, deadline, &candidate.version);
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
    let fresh = !launcher_present && !environment.path(tool.launcher()).exists();
    if !fresh
        && !environment.path(tool.marker()).is_file()
        && tools::active_tool(environment, tool)?
    {
        return Err(ManagerError::Rejected(
            "needs_attention",
            "active sessions have no valid initialization marker",
        ));
    }
    if !fresh {
        tools::inspect_live(environment, tool)?;
    }
    let fresh_target = if fresh {
        Some(target(environment, tool)?.ok_or(ManagerError::Rejected(
            "unapproved_target",
            "fresh installation needs an approved vendor target",
        ))?)
    } else {
        None
    };
    let policy = configuration::plan_policy(environment, tool, fresh && consent)?;
    let before = environment.settings()?;
    let mut migration = crate::migration::begin(environment, tool, &policy)?;
    let result: Result<OperationOutcome> = (|| {
        configuration::apply_policy(environment, &policy)?;
        if let Some(selected) = &fresh_target {
            let package = install_candidate(environment, tool, selected, deadline)?;
            if tools::active_tool(environment, tool)?
                || tools::entry_exists(&environment.path(tool.launcher()))?
            {
                return Err(ManagerError::Rejected(
                    "selection_changed",
                    "live installation appeared during setup",
                ));
            }
            tools::install_launchers(environment, tool, &package)?;
        }
        let generation = generations::capture_with_live_package(environment, tool, deadline)?;
        if let Some(transaction) = &mut migration {
            transaction.disable(environment)?;
        }
        configuration::activate(environment, tool)?;
        configuration::record_policy(environment, tool)?;
        crate::environment::write_bytes(
            &environment.path(tool.marker()),
            b"ai-cli-manager initialized\n",
        )?;
        if let Some(transaction) = &mut migration {
            transaction.commit(environment)?;
        }
        crate::unraid::reconcile_cron(environment)?;
        let mut outcome = OperationOutcome::persisted(
            json!({"generation_identifier":generation.manifest.generation_identifier}),
        );
        if fresh {
            outcome.installation = AttemptOutcome::Succeeded;
        }
        Ok(outcome)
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
        return Err(error.after_rollback(rollback));
    }
    result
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
        | Operation::RestoreVersion { .. } => update(&operation, environment, tool, deadline),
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
