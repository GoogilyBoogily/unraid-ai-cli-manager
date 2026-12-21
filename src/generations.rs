mod relocation;
mod updates;
mod usage;
use crate::{
    domain::{Context, ManagerError, OperationOutcome, Result, Tool},
    environment::{Environment, private_directory, replace_json, write_json},
    tools::{self, AgentPersistence, PackageSelection},
};
pub(crate) use relocation::relocate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt, symlink},
    path::{Component, Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
pub(crate) use updates::{Updates, accept};
pub(crate) use usage::{cleanup, usage};

pub(crate) struct StorageLease {
    directory: File,
    anchor: PathBuf,
}
impl StorageLease {
    pub(crate) fn acquire(environment: &Environment, tool: Tool, create: bool) -> Result<Self> {
        Self::open(
            environment,
            environment.settings()?.storage_path(tool),
            create,
            false,
        )
    }
    pub(crate) fn open(
        environment: &Environment,
        path: &str,
        create: bool,
        exclusive: bool,
    ) -> Result<Self> {
        let parent = crate::storage::parent(environment, path)?;
        let tool_root = crate::storage::anchor(&parent)
            .join(Path::new(path).file_name().expect("validated storage path"));
        if create {
            match fs::create_dir(&tool_root) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && !exclusive => {}
                Err(source) => {
                    return Err(ManagerError::Io {
                        context: "cannot create mounted persistence root",
                        source,
                    });
                }
            }
        }
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::NOFOLLOW).bits() as i32,
            )
            .open(tool_root)
            .context("cannot pin persistence root")?;
        crate::storage::verify_mount(environment, path, &directory)?;
        let metadata = rustix::fs::fstat(&directory)
            .map_err(io::Error::from)
            .context("cannot verify persistence ownership")?;
        if metadata.st_uid != rustix::process::geteuid().as_raw() {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "persistence root must belong to the manager user",
            ));
        }
        if !create && metadata.st_mode & 0o077 != 0 {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "storage directory must be private",
            ));
        }
        if create {
            rustix::fs::fchmod(&directory, rustix::fs::Mode::RWXU)
                .map_err(io::Error::from)
                .context("cannot protect persistence root")?;
        }
        let anchor = crate::storage::anchor(&directory);
        Ok(Self { directory, anchor })
    }
    pub(crate) fn root(&self) -> PathBuf {
        self.anchor.clone()
    }
    pub(crate) fn available_bytes(&self) -> Result<u64> {
        available_bytes(&self.directory)
    }
}
pub(crate) fn available_bytes(directory: &File) -> Result<u64> {
    let status = rustix::fs::fstatvfs(directory)
        .map_err(io::Error::from)
        .context("cannot inspect appdata capacity")?;
    Ok(status.f_bavail.saturating_mul(status.f_frsize))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub(crate) manager: String,
    pub(crate) format_version: u32,
    pub(crate) tool: Tool,
    pub(crate) generation_identifier: String,
    pub(crate) predecessor_identifier: Option<String>,
    pub(crate) created_at: u64,
    pub(crate) package: PackageSelection,
    #[serde(default)]
    package_identifier: Option<String>,
    #[serde(default)]
    pub(crate) live_package_error: Option<String>,
    #[serde(default)]
    incremental: bool,
    #[serde(default)]
    databases: Option<Vec<PathBuf>>,
    #[serde(default)]
    sealed: bool,
}
pub(crate) struct CommittedGeneration {
    pub(crate) storage: StorageLease,
    pub(crate) manifest: Manifest,
}

pub(crate) fn timestamp() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ManagerError::Rejected("clock_failure", "system clock precedes epoch"))?
        .as_secs())
}

fn valid_identifier(identifier: &str) -> bool {
    identifier.starts_with("generation-")
        && identifier.len() <= 100
        && identifier
            .bytes()
            .all(|character| character.is_ascii_alphanumeric() || character == b'-')
}

fn package_root(path: &Path, manifest: &Manifest) -> Result<PathBuf> {
    match (manifest.format_version, &manifest.package_identifier) {
        (1, None) => Ok(path.join("root")),
        (2..=4, Some(identifier)) if valid_identifier(identifier) => {
            let packages = path
                .parent()
                .and_then(Path::parent)
                .expect("generation directory")
                .join("packages");
            let package = packages.join(identifier);
            for directory in [&packages, &package] {
                if !fs::symlink_metadata(directory)
                    .context("cached package missing")?
                    .is_dir()
                {
                    return Err(ManagerError::Rejected(
                        "invalid_package",
                        "unsafe cached package directory",
                    ));
                }
            }
            Ok(package)
        }
        _ => Err(ManagerError::Rejected(
            "invalid_generation",
            "invalid package reference",
        )),
    }
}

pub(crate) fn recovery_root(
    env: &Environment,
    storage: &StorageLease,
    tool: Tool,
) -> Result<(PathBuf, Option<tempfile::TempDir>)> {
    let (path, manifest) = selected(env, storage, tool, "current", false)?.ok_or(
        ManagerError::Rejected("missing_generation", "no committed conversation state"),
    )?;
    let temp = if tool == Tool::Opencode && manifest.sealed {
        let temp =
            tempfile::tempdir_in(env.path("/root")).context("cannot stage recovery evidence")?;
        crate::credentials::materialize(
            env,
            tool,
            &path,
            &manifest.generation_identifier,
            temp.path(),
        )?;
        Some(temp)
    } else {
        None
    };
    Ok((path.join("root").join(tool.persistence().state), temp))
}

fn selected(
    environment: &Environment,
    storage: &StorageLease,
    tool: Tool,
    selector: &str,
    check_databases: bool,
) -> Result<Option<(PathBuf, Manifest)>> {
    let root = storage.root();
    let target = match fs::read_link(root.join(selector)) {
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if selector == "current"
                && (tools::entry_exists(&root.join("previous"))?
                    || tools::entry_exists(&root.join("last-success.json"))?)
            {
                return Err(ManagerError::Rejected(
                    "missing_generation",
                    "current selector is missing from initialized storage",
                ));
            }
            return Ok(None);
        }
        Err(source) => {
            return Err(ManagerError::Io {
                context: "cannot read current generation selector",
                source,
            });
        }
    };
    let components: Vec<_> = target.components().collect();
    if components.len() != 2 || components[0] != Component::Normal("generations".as_ref()) {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "generation selector is unsafe",
        ));
    }
    let identifier = components[1]
        .as_os_str()
        .to_str()
        .ok_or(ManagerError::Rejected(
            "invalid_generation",
            "generation identifier is invalid",
        ))?;
    if !valid_identifier(identifier) {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "generation identifier is invalid",
        ));
    }
    let path = root.join(&target);
    let canonical = path
        .canonicalize()
        .context("selected generation is missing")?;
    let generations = root.join("generations");
    if fs::symlink_metadata(&generations)
        .context("generation directory is missing")?
        .file_type()
        .is_symlink()
        || !canonical.starts_with(
            generations
                .canonicalize()
                .context("cannot resolve generation directory")?,
        )
        || fs::symlink_metadata(&path)
            .context("selected generation is missing")?
            .file_type()
            .is_symlink()
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "generation escapes its managed directory",
        ));
    }
    if !fs::symlink_metadata(path.join("manifest.json"))
        .context("generation manifest is missing")?
        .is_file()
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "manifest must be a regular file",
        ));
    }
    let manifest: Manifest = serde_json::from_slice(
        &fs::read(path.join("manifest.json")).context("generation manifest is missing")?,
    )?;
    if manifest.manager != "ai-cli-manager"
        || manifest.tool != tool
        || manifest.generation_identifier != identifier
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "generation manifest does not match its selector",
        ));
    }
    if !fs::symlink_metadata(path.join("root"))
        .context("missing generation payload")?
        .is_dir()
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "unsafe generation payload",
        ));
    }
    if manifest.sealed != tools::entry_exists(&path.join(crate::credentials::SEALED))?
        || (manifest.sealed
            && (manifest.format_version != 4
                || tools::entry_exists(&path.join("root").join(
                    tool.persistence().credential.ok_or(ManagerError::Rejected(
                        "credential_unavailable",
                        "unknown credential",
                    ))?,
                ))?))
    {
        return Err(ManagerError::Rejected(
            "credential_unavailable",
            "invalid sealed generation",
        ));
    }
    tools::validate_state(&path.join("root"), &environment.path("/root"), tool)?;
    tools::validate_package(&package_root(&path, &manifest)?, tool, &manifest.package)?;
    if check_databases && tool.persistence().sqlite {
        let payload = path.join("root");
        let inventory = database_inventory(&payload, tool)?;
        if manifest.format_version >= 3 && manifest.databases.as_ref() != Some(&inventory) {
            return Err(ManagerError::Rejected(
                "invalid_generation",
                "saved database inventory has changed",
            ));
        }
        for database in inventory {
            crate::sqlite::validate_database(&payload.join(database))?;
        }
    }
    Ok(Some((path, manifest)))
}

fn database_inventory(payload: &Path, tool: Tool) -> Result<Vec<PathBuf>> {
    if !tool.persistence().sqlite {
        return Ok(Vec::new());
    }
    Ok(
        tools::database_paths(&payload.join(tool.persistence().state))?
            .into_iter()
            .map(|path| {
                path.strip_prefix(payload)
                    .expect("database within state")
                    .to_owned()
            })
            .collect(),
    )
}

fn finish_publication(root: &Path) -> Result<()> {
    let journal = root.join("publication.json");
    let Some(bytes) = crate::configuration::read_optional(&journal)? else {
        return Ok(());
    };
    let pending: Value = serde_json::from_slice(&bytes)?;
    let current = pending["current"]
        .as_str()
        .filter(|id| valid_identifier(id))
        .ok_or(ManagerError::Rejected(
            "invalid_journal",
            "invalid publication selector",
        ))?;
    let previous = pending["previous"]
        .as_str()
        .filter(|id| valid_identifier(id))
        .ok_or(ManagerError::Rejected(
            "invalid_journal",
            "invalid publication predecessor",
        ))?;
    match fs::read_link(root.join("current")) {
        Ok(target) if target == Path::new("generations").join(current) => {
            select_generation(root, "previous", previous)?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            select_generation(root, "previous", previous)?;
        }
        Err(source) => {
            return Err(ManagerError::Io {
                context: "cannot reconcile published selector",
                source,
            });
        }
    }
    fs::remove_file(journal).context("cannot complete publication journal")?;
    File::open(root)
        .context("cannot open published root")?
        .sync_all()
        .context("cannot sync completed journal")
}

fn select_generation(root: &Path, selector: &str, identifier: &str) -> Result<()> {
    let stage = tempfile::tempdir_in(root).context("cannot stage selector")?;
    let link = stage.path().join("link");
    symlink(Path::new("generations").join(identifier), &link)
        .context("cannot stage generation selector")?;
    fs::rename(link, root.join(selector)).context("cannot replace generation selector")?;
    File::open(root)
        .context("cannot open persistence root")?
        .sync_all()
        .context("cannot sync selector")
}

fn recovery_warning(root: &Path) -> Result<Option<Value>> {
    crate::configuration::read_optional(&root.join("recovery-warning.json"))?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(ManagerError::from))
        .transpose()
}

fn same_credential(tool: Tool, left: &Path, right: &Path, live: bool) -> Result<bool> {
    for path in [left, right] {
        if !tools::entry_exists(path)?
            || !fs::symlink_metadata(path)
                .context("cannot inspect saved credential")?
                .is_file()
        {
            return Ok(false);
        }
    }
    if tool == Tool::Opencode {
        return Ok(crate::credentials::opencode_identity(left, true)?
            == crate::credentials::opencode_identity(right, !live)?);
    }
    Ok(fs::read(left).context("cannot compare earlier credential")?
        == fs::read(right).context("cannot compare saved credential")?)
}

fn matches_saved_auth(
    env: &Environment,
    tool: Tool,
    previous: &Path,
    id: &str,
    home: &Path,
    live: bool,
) -> Result<bool> {
    let Some(relative) = tool.persistence().credential else {
        return Ok(true);
    };
    let temporary;
    let saved = if tools::entry_exists(&previous.join(crate::credentials::SEALED))? {
        temporary =
            tempfile::tempdir_in(env.path("/root")).context("cannot stage earlier credential")?;
        crate::credentials::materialize(env, tool, previous, id, temporary.path())?;
        temporary.path().join(relative)
    } else {
        previous.join("root").join(relative)
    };
    let candidate = home.join(relative);
    same_credential(tool, &saved, &candidate, live)
}

fn authentication_record(
    env: &Environment,
    root: &Path,
    staging: &Path,
    manifest: &Manifest,
) -> Result<Option<Value>> {
    let Some(credential) = manifest.tool.persistence().credential else {
        return Ok(None);
    };
    let mut valid_for = Vec::new();
    let home = staging.join("root");
    if manifest.sealed || tools::entry_exists(&home.join(credential))? {
        valid_for.push(&manifest.generation_identifier);
        if let Some(previous) = &manifest.predecessor_identifier
            && valid_identifier(previous)
            && authentication_confirmed(root, previous)?
        {
            let temporary;
            let candidate = if manifest.sealed {
                temporary = tempfile::tempdir_in(env.path("/root"))
                    .context("cannot compare saved credentials")?;
                crate::credentials::materialize(
                    env,
                    manifest.tool,
                    staging,
                    &manifest.generation_identifier,
                    temporary.path(),
                )?;
                temporary.path()
            } else {
                &home
            };
            if matches_saved_auth(
                env,
                manifest.tool,
                &root.join("generations").join(previous),
                previous,
                candidate,
                false,
            )? {
                valid_for.push(previous);
            }
        }
    }
    Ok(Some(json!({"valid_for":valid_for})))
}

fn authentication_confirmed(root: &Path, identifier: &str) -> Result<bool> {
    let Some(bytes) = crate::configuration::read_optional(&root.join("authentication.json"))?
    else {
        return Ok(false);
    };
    let record: Value = serde_json::from_slice(&bytes)?;
    Ok(record["valid_for"]
        .as_array()
        .is_some_and(|items| items.iter().any(|value| value == identifier)))
}

fn record_recovery(root: &Path, identifier: &str) -> Result<()> {
    let mut preserved = recovery_warning(root)?
        .and_then(|value| value["preserved"].as_array().cloned())
        .unwrap_or_default();
    for entry in
        fs::read_dir(root.join("generations")).context("cannot inspect recovery candidates")?
    {
        let entry = entry.context("cannot read recovery candidate")?;
        if let Some(name) = entry.file_name().to_str()
            && valid_identifier(name)
            && name != identifier
            && !preserved.iter().any(|value| value == name)
        {
            preserved.push(json!(name));
        }
    }
    replace_json(
        &root.join("recovery-warning.json"),
        &json!({"restored":identifier,"preserved":preserved,"time":timestamp()?}),
    )?;
    select_generation(root, "current", identifier)
}

fn synchronize_tree(root: &Path) -> Result<()> {
    let mut paths = tools::walk(root)?;
    paths.push(root.to_owned());
    for path in paths
        .iter()
        .filter(|path| path.is_file() && !path.is_symlink())
    {
        File::open(path)
            .context("cannot open snapshot file for sync")?
            .sync_all()
            .context("cannot sync snapshot file")?;
    }
    for path in paths
        .iter()
        .rev()
        .filter(|path| path.is_dir() && !path.is_symlink())
    {
        File::open(path)
            .context("cannot open snapshot directory for sync")?
            .sync_all()
            .context("cannot sync snapshot directory")?;
    }
    Ok(())
}

pub(crate) fn capture(
    environment: &Environment,
    tool: Tool,
    deadline: Instant,
) -> Result<CommittedGeneration> {
    if !environment.path(tool.marker()).is_file() {
        return Err(ManagerError::Rejected(
            "initialization_required",
            "restore marker is missing; refusing backup",
        ));
    }
    capture_validated_live(environment, tool, deadline, true)
}

pub(crate) fn capture_with_live_package(
    environment: &Environment,
    tool: Tool,
    deadline: Instant,
) -> Result<CommittedGeneration> {
    if !environment.path(tool.marker()).is_file() && tools::active_tool(environment, tool)? {
        return Err(ManagerError::Rejected(
            "needs_attention",
            "active sessions have no valid initialization marker",
        ));
    }
    capture_validated_live(environment, tool, deadline, false)
}

fn inspect_candidate(
    environment: &Environment,
    tool: Tool,
    known: Option<&Manifest>,
    deadline: Instant,
) -> Result<PackageSelection> {
    let selection = tools::inspect_live(environment, tool)?;
    if !known.is_some_and(|manifest| manifest.package == selection) {
        tools::probe_version(
            environment,
            &environment.path("/root"),
            &selection,
            deadline,
        )?;
    }
    Ok(selection)
}

fn supports_hardlinks(staging: &Path) -> Result<bool> {
    let probe = tempfile::tempdir_in(staging).context("cannot create storage probe")?;
    let file = probe.path().join("source");
    let link = probe.path().join("link");
    fs::write(&file, []).context("cannot write storage probe")?;
    if let Err(error) = fs::hard_link(&file, &link) {
        return match error.kind() {
            io::ErrorKind::Unsupported
            | io::ErrorKind::PermissionDenied
            | io::ErrorKind::CrossesDevices => Ok(false),
            _ => Err(ManagerError::Io {
                context: "cannot probe hardlink support",
                source: error,
            }),
        };
    }
    let left = file.metadata().context("cannot inspect storage probe")?;
    let right = link
        .metadata()
        .context("cannot inspect storage probe link")?;
    Ok(left.dev() == right.dev()
        && left.ino() == right.ino()
        && left.nlink() == 2
        && right.nlink() == 2)
}

fn check_capacity(
    storage: &StorageLease,
    tool: Tool,
    home: &Path,
    package_source: Option<&Path>,
) -> Result<()> {
    if storage.available_bytes()? < required_bytes(tool, home, package_source)? {
        return Err(ManagerError::Rejected(
            "insufficient_capacity",
            "insufficient capacity for a complete new generation",
        ));
    }
    Ok(())
}

pub(crate) fn required_bytes(
    tool: Tool,
    home: &Path,
    package_source: Option<&Path>,
) -> Result<u64> {
    let live = home.join(tool.persistence().state);
    let package_path = home.join(tool.persistence().package);
    let mut required = tools::walk_excluding(&live, Some(&package_path))?
        .iter()
        .try_fold(0u64, |total, path| -> Result<u64> {
            let metadata = fs::symlink_metadata(path).context("cannot estimate backup capacity")?;
            Ok(total.saturating_add(if metadata.is_file() {
                metadata.len()
            } else {
                0
            }))
        })?;
    for relative in tool.persistence().extra_files {
        match fs::symlink_metadata(home.join(relative)) {
            Ok(metadata) => required = required.saturating_add(metadata.len()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(ManagerError::Io {
                    context: "cannot estimate extra state capacity",
                    source,
                });
            }
        }
    }
    if let Some(source) = package_source {
        for path in tools::walk(&source.join(tool.persistence().package))? {
            let metadata =
                fs::symlink_metadata(path).context("cannot estimate package capacity")?;
            if metadata.is_file() {
                required = required.saturating_add(metadata.len());
            }
        }
    }
    Ok(required.saturating_add(64 * 1024 * 1024))
}

fn capture_validated_live(
    environment: &Environment,
    tool: Tool,
    deadline: Instant,
    allow_cached: bool,
) -> Result<CommittedGeneration> {
    let storage = StorageLease::acquire(environment, tool, true)?;
    capture_into(environment, tool, deadline, allow_cached, storage)
}

fn capture_into(
    environment: &Environment,
    tool: Tool,
    deadline: Instant,
    allow_cached: bool,
    storage: StorageLease,
) -> Result<CommittedGeneration> {
    let _authentication = crate::jobs::lock_file(
        &environment.path(format!("/run/ai-cli-manager/{}-auth.lock", tool.name())),
    )?;
    finish_publication(&storage.root())?;
    let previous = selected(environment, &storage, tool, "current", true)?;
    let home = environment.path("/root");
    let encrypt = environment.settings()?.tool(tool).encrypt_credentials;
    if let Some(previous) = previous.as_ref()
        && let Some(file) = tool.persistence().credential
        && (previous.1.sealed || tools::entry_exists(&previous.0.join("root").join(file))?)
        && match matches_saved_auth(
            environment,
            tool,
            &previous.0,
            &previous.1.generation_identifier,
            &home,
            true,
        ) {
            Ok(equal) => !equal,
            Err(ManagerError::Rejected(
                "credential_key_unavailable" | "credential_unavailable",
                _,
            )) if !encrypt => true,
            Err(error) => return Err(error),
        }
    {
        crate::credentials::revoke(&storage.root())?;
    }
    tools::validate_state(&home, &home, tool)?;
    let known = previous.as_ref().map(|(_, manifest)| manifest);
    let (mut package, mut live_package_error) =
        match inspect_candidate(environment, tool, known, deadline) {
            Ok(selection) => (selection, None),
            Err(error) => match known {
                Some(manifest) if allow_cached => {
                    (manifest.package.clone(), Some(error.code().to_owned()))
                }
                _ => return Err(error),
            },
        };
    let cached = previous
        .as_ref()
        .filter(|(_, manifest)| manifest.package == package);
    let mut reuse = cached.and_then(|(_, manifest)| manifest.package_identifier.clone());
    let source = match cached {
        Some((path, manifest)) => package_root(path, manifest)?,
        None => home.clone(),
    };
    check_capacity(
        &storage,
        tool,
        &home,
        reuse.is_none().then_some(source.as_path()),
    )?;
    let root = storage.root();
    private_directory(&root.join("generations"))?;
    private_directory(&root.join(".staging"))?;

    let staging = tempfile::Builder::new()
        .prefix("generation-")
        .tempdir_in(root.join(".staging"))
        .context("cannot create snapshot staging directory")?;
    let identifier = staging
        .path()
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or(ManagerError::Rejected(
            "invalid_generation",
            "cannot name generation",
        ))?
        .to_owned();
    let payload = staging.path().join("root");
    write_json(
        &staging.path().join("owner.json"),
        &json!({"manager":"ai-cli-manager", "generation_identifier":identifier}),
    )?;
    private_directory(&payload)?;
    let basis = previous
        .as_ref()
        .map(|(path, _)| path.join("root").join(tool.persistence().state));
    let incremental = basis.is_some() && supports_hardlinks(staging.path())?;
    let basis = if incremental { basis.as_deref() } else { None };
    let sealed = encrypt
        && crate::credentials::capture(environment, tool, staging.path(), &identifier, deadline)?;
    tools::capture_state(environment, encrypt, tool, &payload, basis, deadline)?;
    if live_package_error.is_none() {
        let check = tools::inspect_live(environment, tool).and_then(|current| {
            if current == package {
                Ok(())
            } else {
                Err(ManagerError::Rejected(
                    "package_changed",
                    "package changed during save",
                ))
            }
        });
        if let Err(error) = check {
            let Some(prior) =
                known.filter(|prior| allow_cached && prior.package_identifier.is_some())
            else {
                return Err(error);
            };
            reuse = prior.package_identifier.clone();
            package = prior.package.clone();
            live_package_error = Some(error.code().to_owned());
        }
    }
    let package_identifier = if let Some(existing) = reuse {
        existing
    } else {
        let packages = root.join("packages");
        private_directory(&packages)?;
        let staged = staging.path().join("package");
        private_directory(&staged)?;
        tools::copy_package(environment, tool, &source, &staged, &package, deadline)?;
        write_json(
            &staged.join("owner.json"),
            &json!({"manager":"ai-cli-manager","tool":tool,"identifier":identifier}),
        )?;
        synchronize_tree(&staged)?;
        fs::rename(staged, packages.join(&identifier)).context("cannot publish package")?;
        File::open(packages)
            .context("cannot open package directory")?
            .sync_all()
            .context("cannot sync package directory")?;
        identifier.clone()
    };
    let manifest = Manifest {
        manager: "ai-cli-manager".to_owned(),
        format_version: 4,
        sealed,
        databases: Some(database_inventory(&payload, tool)?),
        incremental,
        package_identifier: Some(package_identifier),
        live_package_error,
        tool,
        generation_identifier: identifier.clone(),
        predecessor_identifier: previous.map(|(_, manifest)| manifest.generation_identifier),
        created_at: timestamp()?,
        package,
    };
    publish_generation(environment, storage, staging, manifest, deadline)
}

fn publish_generation(
    environment: &Environment,
    storage: StorageLease,
    staging: tempfile::TempDir,
    manifest: Manifest,
    deadline: Instant,
) -> Result<CommittedGeneration> {
    let root = storage.root();
    let identifier = &manifest.generation_identifier;
    write_json(&staging.path().join("manifest.json"), &manifest)?;
    let auth = authentication_record(environment, &root, staging.path(), &manifest)?;
    synchronize_tree(staging.path())?;
    if Instant::now() >= deadline {
        return Err(ManagerError::Rejected(
            "deadline_exceeded",
            "snapshot publication deadline exceeded",
        ));
    }
    let staging_path = staging.path();
    let published = root.join("generations").join(identifier);
    fs::rename(staging_path, &published).context("cannot publish complete generation")?;
    let _published_staging = staging.keep();
    File::open(root.join("generations"))
        .context("cannot open generation directory")?
        .sync_all()
        .context("cannot sync published generation")?;
    if let Some(record) = auth {
        replace_json(&root.join("authentication.json"), &record)?;
    }
    if let Some(previous) = &manifest.predecessor_identifier {
        replace_json(
            &root.join("publication.json"),
            &json!({"current":identifier,"previous":previous}),
        )?;
    }
    select_generation(&root, "current", identifier)?;
    finish_publication(&root)?;
    let receipt_path = root.join("last-success.json");
    let mut receipt = json!({"generation_identifier":identifier,"completed_at":timestamp()?});
    replace_json(&receipt_path, &receipt)?;

    // Publication is durable. Cleanup must never trigger rollback of a committed save.
    if let Err(error) = prune(&root, &manifest) {
        receipt["cleanup_warning"] = json!(error.code());
        if replace_json(&receipt_path, &receipt).is_err() {
            eprintln!("manager cleanup incomplete; could not record cleanup warning");
        }
    }
    Ok(CommittedGeneration { storage, manifest })
}

fn prune(root: &Path, current: &Manifest) -> Result<()> {
    let updates = Updates::read(root)?;
    let warning = recovery_warning(root)?;
    let mut result = Ok(());
    for entry in
        fs::read_dir(root.join("generations")).context("cannot inspect retained generations")?
    {
        let cleanup = entry
            .context("cannot read retained generation")
            .and_then(|entry| prune_generation(entry, current, &updates, warning.as_ref()));
        result = result.and(cleanup);
    }
    for entry in fs::read_dir(root.join(".staging")).context("cannot inspect abandoned staging")? {
        result = result.and(
            entry
                .context("cannot inspect abandoned staging entry")
                .and_then(prune_staging),
        );
    }
    // Retain all packages if any generation's references are uncertain.
    result?;
    if warning.is_none() && tools::entry_exists(&root.join("updates.json"))? {
        for id in usage::obsolete_packages(root, current.tool)? {
            fs::remove_dir_all(root.join("packages").join(id))
                .context("cannot retire unreferenced package cache")?;
        }
    }
    Ok(())
}

fn prune_generation(
    entry: fs::DirEntry,
    current: &Manifest,
    updates: &Updates,
    warning: Option<&Value>,
) -> Result<()> {
    let name = entry.file_name();
    let name = name.to_str().ok_or(ManagerError::Rejected(
        "invalid_generation",
        "invalid retained generation name",
    ))?;
    if !valid_identifier(name)
        || warning
            .and_then(|value| value["preserved"].as_array())
            .is_some_and(|entries| entries.iter().any(|value| value == name))
        || updates.protects(name)
        || name == current.generation_identifier
        || current.predecessor_identifier.as_deref() == Some(name)
    {
        return Ok(());
    }
    if !entry
        .file_type()
        .context("cannot inspect retained generation type")?
        .is_dir()
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "expected generation directory",
        ));
    }
    let path = entry.path().join("manifest.json");
    if !path
        .symlink_metadata()
        .context("cannot inspect retained manifest")?
        .is_file()
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "expected regular generation manifest",
        ));
    }
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(path).context("cannot verify generation ownership")?)?;
    if manifest.manager != "ai-cli-manager"
        || manifest.tool != current.tool
        || manifest.generation_identifier != name
    {
        return Err(ManagerError::Rejected(
            "invalid_generation",
            "refusing to prune unowned data",
        ));
    }
    fs::remove_dir_all(entry.path()).context("cannot prune superseded manager generation")
}

fn prune_staging(entry: fs::DirEntry) -> Result<()> {
    if !entry
        .file_type()
        .context("cannot inspect staging type")?
        .is_dir()
    {
        return Ok(());
    }
    let name = entry.file_name();
    let Some(name) = name.to_str() else {
        return Ok(());
    };
    if !valid_identifier(name) {
        return Ok(());
    }
    let owner_path = entry.path().join("owner.json");
    if !tools::entry_exists(&owner_path)? {
        return Ok(());
    }
    let owner = usage::regular_json(&owner_path)?;
    if owner["manager"] == "ai-cli-manager" && owner["generation_identifier"] == name {
        fs::remove_dir_all(entry.path()).context("cannot remove abandoned manager staging")?;
    }
    Ok(())
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;

    #[test]
    fn interrupted_opencode_restore_checks_accounts_including_live_wal() {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("saved.db");
        let live = dir.path().join("live.db");
        rusqlite::Connection::open(&saved)
            .unwrap()
            .execute_batch(
                "CREATE TABLE credential(value TEXT); INSERT INTO credential VALUES('first');
             CREATE TABLE session_v2(id TEXT);",
            )
            .unwrap();
        fs::copy(&saved, &live).unwrap();
        let db = rusqlite::Connection::open(&live).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; INSERT INTO session_v2 VALUES('session');")
            .unwrap();
        assert!(same_credential(Tool::Opencode, &saved, &live, true).unwrap());
        db.execute_batch("UPDATE credential SET value='second'")
            .unwrap();
        assert!(!same_credential(Tool::Opencode, &saved, &live, true).unwrap());
    }

    #[test]
    fn renamed_share_path_does_not_redirect_storage_writes_to_rootfs() {
        let root = tempfile::tempdir_in("/tmp").expect("fixture");
        fs::write(
            root.path().join(".ai-cli-manager-fixture"),
            "ai-cli-manager-fixture-v1\n",
        )
        .expect("sentinel");
        fs::write(root.path().join(".storage-mounted"), "mounted").expect("mount");
        fs::create_dir_all(root.path().join("mnt/user/appdata")).expect("share");
        let environment = Environment::fixture(root.path()).expect("environment");
        let storage = StorageLease::acquire(&environment, Tool::Claude, true).expect("lease");
        fs::rename(
            root.path().join("mnt/user"),
            root.path().join("mnt/prior-share"),
        )
        .expect("mount path removed");
        fs::create_dir(root.path().join("mnt/user")).expect("rootfs directory");
        private_directory(&storage.root().join("new-generation")).expect("anchored write");
        assert!(!root.path().join("mnt/user/appdata").exists());
        assert!(
            root.path()
                .join("mnt/prior-share/appdata/claude-code")
                .is_dir()
        );
        assert!(
            root.path()
                .join("mnt/prior-share/appdata/claude-code/new-generation")
                .is_dir()
        );
    }
}

fn check_restore_destination(
    environment: &Environment,
    tool: Tool,
    recovering: bool,
) -> Result<()> {
    let live = environment.path("/root").join(tool.persistence().state);
    let spec = tool.persistence();
    let root = environment.path("/root");
    for path in [
        &live,
        &root.join(spec.package),
        &environment.path(tool.launcher()),
    ] {
        if path
            .ancestors()
            .skip(1)
            .take_while(|p| *p != root)
            .any(Path::is_symlink)
        {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "linked agent restore parent",
            ));
        }
    }
    let mut conflict = tools::entry_exists(&environment.path(tool.launcher()))?;
    if tools::entry_exists(&live)? {
        if !fs::symlink_metadata(&live)
            .context("cannot inspect live directory")?
            .is_dir()
        {
            return Err(ManagerError::Rejected(
                "needs_attention",
                "unsafe live state directory",
            ));
        }
        conflict |= fs::read_dir(&live)
            .context("cannot inspect live state")?
            .next()
            .transpose()
            .context("cannot inspect live entry")?
            .is_some();
    }
    for relative in spec.extra_files {
        conflict |= tools::entry_exists(&environment.path("/root").join(relative))?;
    }
    if !recovering && conflict {
        return Err(ManagerError::Rejected(
            "needs_attention",
            "conflicting live state has no valid initialization; refusing restore",
        ));
    }
    Ok(())
}

fn restore_journal(environment: &Environment, tool: Tool) -> PathBuf {
    environment.path(format!("/run/ai-cli-manager/restore-{}.json", tool.name()))
}

fn stage_restore(
    environment: &Environment,
    tool: Tool,
    storage: &StorageLease,
    fallback: bool,
    force_sign_in: bool,
    deadline: Instant,
) -> Result<(tempfile::TempDir, Manifest, bool)> {
    let selector = if fallback { "previous" } else { "current" };
    let (path, manifest) = selected(environment, storage, tool, selector, true)?.ok_or(
        ManagerError::Rejected("missing_generation", "no committed generation exists"),
    )?;
    let store = storage.root();
    let require_sign_in = force_sign_in
        || (manifest.format_version >= 4
            || manifest.sealed
            || fallback
            || tools::entry_exists(&store.join("authentication.json"))?
            || recovery_warning(&store)?.is_some())
            && !authentication_confirmed(&store, &manifest.generation_identifier)?;
    let journal_path = restore_journal(environment, tool);
    let recovering = match fs::read(&journal_path) {
        Ok(bytes) => {
            // Older receipts were left behind after successful restores. They
            // cannot distinguish a partial copy from an unrelated marker loss.
            let journal: Value = serde_json::from_slice(&bytes)?;
            journal["interrupted_restore"] == true
                && journal["generation_identifier"] == manifest.generation_identifier
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(ManagerError::Io {
                context: "cannot inspect restore journal",
                source,
            });
        }
    };
    if !environment.path(tool.marker()).is_file() {
        check_restore_destination(environment, tool, recovering)?;
    }
    let spec = tool.persistence();

    private_directory(&environment.path("/root/.ai-cli-manager"))?;
    let temporary = tempfile::tempdir_in(environment.path("/root/.ai-cli-manager"))
        .context("cannot stage RAM restore")?;
    let candidate = temporary.path().join("root");
    let credential_exclusion = spec
        .credential
        .filter(|_| require_sign_in && tool != Tool::Opencode)
        .map(|file| format!("/{file}"));
    let exclusions: Vec<_> = credential_exclusion.iter().map(String::as_str).collect();
    tools::transfer(
        environment,
        &path.join("root"),
        &candidate,
        &exclusions,
        deadline,
    )?;
    if manifest.sealed && (!require_sign_in || tool == Tool::Opencode) {
        crate::credentials::materialize(
            environment,
            tool,
            &path,
            &manifest.generation_identifier,
            &candidate,
        )?;
    }
    if require_sign_in && tool == Tool::Opencode {
        crate::credentials::sanitize_opencode(&candidate)?;
    }
    if manifest.package_identifier.is_some() {
        let relative = spec.package;
        let boundary = if Path::new(relative).starts_with(spec.state) {
            Path::new(relative)
        } else {
            Path::new(relative)
                .ancestors()
                .find(|part| part.components().count() == 1)
                .expect("nonempty package path")
        };
        if !fs::symlink_metadata(candidate.join(tool.persistence().state))
            .context("missing staged state")?
            .is_dir()
            || tools::entry_exists(&candidate.join(boundary))?
        {
            return Err(ManagerError::Rejected(
                "invalid_generation",
                "state overlaps the package cache",
            ));
        }
        let source = package_root(&path, &manifest)?;
        tools::transfer(
            environment,
            &source.join(relative),
            &candidate.join(relative),
            &[],
            deadline,
        )?;
    }
    tools::validate_payload(
        &candidate,
        &environment.path("/root"),
        tool,
        &manifest.package,
    )?;
    tools::probe_version(environment, &candidate, &manifest.package, deadline)?;
    Ok((temporary, manifest, recovering))
}

pub(crate) fn restore(
    environment: &Environment,
    tool: Tool,
    deadline: Instant,
) -> Result<OperationOutcome> {
    if tools::entry_exists(&environment.path(tool.marker()))? {
        tools::inspect_live(environment, tool)?;
        // A hot plugin upgrade reuses this boot's RAM state. Reconcile only
        // managed hooks while the restore worker holds the tool lock.
        if tool == Tool::Codex && environment.settings()?.tool(tool).enabled {
            crate::configuration::reconcile_live_codex_hooks(environment, true)?;
        }
        return Ok(OperationOutcome::unchanged(
            json!({"ram_authoritative":true}),
        ));
    }
    if tools::active_tool(environment, tool)? {
        return Err(ManagerError::Rejected(
            "needs_attention",
            "active tool sessions prevent restore",
        ));
    }
    let storage = StorageLease::acquire(environment, tool, false)?;
    let store = storage.root();
    finish_publication(&store)?;
    let attempt = |fallback| stage_restore(environment, tool, &storage, fallback, false, deadline);
    let (prepared, fallback) = match attempt(false) {
        Ok(prepared) => (prepared, false),
        Err(error)
            if matches!(
                error.code(),
                "credential_key_unavailable"
                    | "credential_unavailable"
                    | "needs_attention"
                    | "command_failed"
                    | "deadline_exceeded"
                    | "cancelled"
            ) =>
        {
            return Err(error);
        }
        Err(error) => {
            if !tools::entry_exists(&store.join("previous"))? {
                return Err(error);
            }
            (attempt(true)?, true)
        }
    };
    let (temporary, manifest, recovering) = prepared;
    if tools::active_tool(environment, tool)? {
        return Err(ManagerError::Rejected(
            "needs_attention",
            "a session started during restore",
        ));
    }
    check_restore_destination(environment, tool, recovering)?;
    if fallback {
        record_recovery(&store, &manifest.generation_identifier)?;
    }
    let outcome = install_prepared(environment, tool, temporary, manifest, recovering, deadline)?;
    publish_marker(environment, tool)?;
    Ok(outcome)
}

fn publish_marker(environment: &Environment, tool: Tool) -> Result<()> {
    // Consume retry authority first. A crash between these writes must
    // require review rather than allowing another copy over initialized RAM.
    fs::remove_file(restore_journal(environment, tool)).context("cannot retire restore journal")?;
    fs::write(environment.path(tool.marker()), "ai-cli-manager restored\n")
        .context("cannot publish boot restore marker")
}

fn install_prepared(
    environment: &Environment,
    tool: Tool,
    temporary: tempfile::TempDir,
    manifest: Manifest,
    recovering: bool,
    deadline: Instant,
) -> Result<OperationOutcome> {
    let candidate = temporary.path().join("root");
    let spec = tool.persistence();
    let live = environment.path("/root").join(spec.state);
    if recovering {
        verify_partial_restore(environment, tool, &candidate, &manifest.package, deadline)?;
        merge_recovery(&candidate, &environment.path("/root"), tool)?;
    }
    write_json(
        &restore_journal(environment, tool),
        &json!({"generation_identifier":manifest.generation_identifier,"interrupted_restore":true}),
    )?;
    tools::transfer(
        environment,
        &candidate.join(spec.state),
        &live,
        &[],
        deadline,
    )?;
    for relative in spec.extra_files {
        let source = candidate.join(relative);
        if tools::entry_exists(&source)? {
            tools::copy_entry(&source, &environment.path("/root").join(relative))?;
        }
    }
    if !Path::new(spec.package).starts_with(spec.state) {
        tools::transfer(
            environment,
            &candidate.join(spec.package),
            &environment.path("/root").join(spec.package),
            &[],
            deadline,
        )?;
    }
    tools::protect_state(&live)?;
    tools::install_launchers(environment, tool, &manifest.package)?;
    let policy = crate::configuration::plan_policy(
        environment,
        tool,
        false,
        environment.settings()?.tool(tool).enabled,
    )?;
    crate::configuration::apply_policy(environment, &policy)
        .and_then(|()| crate::configuration::record_policy(environment, tool))
        .map_err(|error| {
            error.after_rollback(crate::configuration::rollback_policy(environment, &policy))
        })?;

    Ok(OperationOutcome::persisted(
        json!({"generation_identifier":manifest.generation_identifier}),
    ))
}

fn verify_partial_restore(
    environment: &Environment,
    tool: Tool,
    candidate: &Path,
    package: &PackageSelection,
    deadline: Instant,
) -> Result<()> {
    let conflict = || {
        ManagerError::Rejected(
            "needs_attention",
            "live state changed after interrupted restore; preserve it before retrying",
        )
    };
    if tools::entry_exists(&environment.path(tool.launcher()))?
        && tools::inspect_live(environment, tool)? != *package
    {
        return Err(conflict());
    }
    let root = environment.path("/root");
    let spec = tool.persistence();
    let history = Path::new(spec.state).join("history.jsonl");
    let mergeable = |relative: &Path| {
        (relative == history
            || spec
                .merge_json
                .iter()
                .any(|file| relative == Path::new(file)))
            && [root.join(relative), candidate.join(relative)]
                .iter()
                .all(|file| file.is_file() && !file.is_symlink())
    };
    for file in spec.extra_files {
        if tools::entry_exists(&root.join(file))? && !mergeable(Path::new(file)) {
            return Err(conflict());
        }
    }
    // Compare in reverse: missing live files are expected after interruption.
    // Every existing file or link must match the staged copy unless merged.
    for dir in [spec.state, spec.package] {
        if dir == spec.package && Path::new(dir).starts_with(spec.state) {
            continue;
        }
        let live = root.join(dir);
        if !tools::entry_exists(&live)? {
            continue;
        }
        if !live.is_dir() || live.is_symlink() {
            return Err(conflict());
        }
        // --force lets the dry run report directory-to-link conflicts as
        // itemized differences instead of exiting with transfer error 23.
        let mut args = vec!["--dry-run".into(), "--force".into(), "-rlDci".into()];
        for relative in spec
            .merge_json
            .iter()
            .map(Path::new)
            .chain([history.as_path()])
        {
            if let Ok(path) = relative.strip_prefix(dir)
                && mergeable(relative)
            {
                args.push(format!("--exclude=/{}", path.display()).into());
            }
        }
        args.extend([
            "--".into(),
            live.join("").into_os_string(),
            candidate.join(dir).join("").into_os_string(),
        ]);
        if !crate::process::run_checked(environment, "rsync", &args, deadline)?.is_empty() {
            return Err(conflict());
        }
    }
    if tools::active_tool(environment, tool)? {
        return Err(conflict());
    }
    Ok(())
}

fn merge_recovery(candidate: &Path, live_root: &Path, tool: Tool) -> Result<()> {
    let json_paths = tool.persistence().merge_json;
    for relative in json_paths {
        let live = live_root.join(relative);
        let persisted = candidate.join(relative);
        if live.is_file() && !live.is_symlink() && persisted.is_file() && !persisted.is_symlink() {
            let merged = tools::merge_json(
                serde_json::from_slice(
                    &fs::read(&persisted).context("cannot read recovery configuration")?,
                )?,
                serde_json::from_slice(
                    &fs::read(&live).context("cannot read live recovery configuration")?,
                )?,
            );
            write_json(&persisted, &merged)?;
        }
    }
    let history = Path::new(tool.persistence().state).join("history.jsonl");
    let relative = &history;
    if live_root.join(relative).is_file()
        && !live_root.join(relative).is_symlink()
        && candidate.join(relative).is_file()
        && !candidate.join(relative).is_symlink()
    {
        let merged = tools::merge_history(
            &fs::read_to_string(candidate.join(relative))
                .context("cannot read persisted history")?,
            &fs::read_to_string(live_root.join(relative)).context("cannot read live history")?,
        );
        fs::write(candidate.join(relative), merged).context("cannot stage merged history")?;
    }
    Ok(())
}

pub(crate) fn status_summary(environment: &Environment, tool: Tool) -> Result<Value> {
    let root = environment.path(environment.settings()?.storage_path(tool));
    if !root.exists() {
        return Ok(json!({"version":null,"last_backup":null,"last_update":null}));
    }
    let storage = StorageLease::acquire(environment, tool, false)?;
    let generation = selected(environment, &storage, tool, "current", false)?;
    let mut receipts = Vec::new();
    let mut cleanup_warning = false;
    for name in ["last-success.json", "last-update.json"] {
        let receipt = match crate::configuration::read_optional(&storage.root().join(name))? {
            Some(bytes) => {
                let value: Value = serde_json::from_slice(&bytes)?;
                if name == "last-success.json" {
                    cleanup_warning = value["cleanup_warning"].is_string();
                }
                value["completed_at"].as_u64()
            }
            None => None,
        };
        receipts.push(receipt);
    }
    Ok(
        json!({"cleanup_warning":cleanup_warning,"updates":Updates::read(&storage.root())?.summary(),"available_bytes":storage.available_bytes()?,"recovery_warning":recovery_warning(&storage.root())?.is_some(),"persistence_method":generation.as_ref().map(|(_,manifest)|if manifest.incremental {"hardlink"}else{"copy"}),"live_package_error":generation.as_ref().and_then(|(_,manifest)|manifest.live_package_error.as_ref()),"version":generation.map(|(_,manifest)|manifest.package.version),"last_backup":receipts[0],"last_update":receipts[1]}),
    )
}
