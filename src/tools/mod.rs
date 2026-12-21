mod adapter;
mod persistence;
use crate::{
    domain::{Context, ManagerError, Result, Tool},
    environment::{Environment, private_directory},
    process, sqlite,
};
pub(crate) use persistence::AgentPersistence;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PackageSelection {
    pub(crate) version: String,
    pub(crate) relative_executable: PathBuf,
}

pub(crate) fn walk(root: &Path) -> Result<Vec<PathBuf>> {
    walk_excluding(root, None)
}

pub(crate) fn walk_excluding(root: &Path, excluded: Option<&Path>) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).context("cannot enumerate managed state")? {
            let entry = entry.context("cannot inspect managed directory entry")?;
            let path = entry.path();
            if Some(path.as_path()) == excluded {
                continue;
            }
            let metadata = fs::symlink_metadata(&path).context("cannot inspect managed file")?;
            if metadata.is_dir() {
                pending.push(path.clone());
            }
            paths.push(path);
        }
    }
    Ok(paths)
}

fn executable(path: &Path) -> Result<()> {
    let metadata = fs::metadata(path).context("required executable is missing")?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "required package executable is invalid",
        ));
    }
    Ok(())
}

pub(crate) fn probe_version(
    environment: &Environment,
    home: &Path,
    selection: &PackageSelection,
    deadline: Instant,
) -> Result<()> {
    let isolated_home =
        tempfile::tempdir_in(environment.path("/root")).context("cannot isolate version check")?;
    let output = process::run_path(
        environment,
        &home.join(&selection.relative_executable),
        &[OsString::from("--version")],
        deadline.min(Instant::now() + Duration::from_secs(10)),
        None,
        Some(isolated_home.path()),
    )?;
    if !output.success
        || !std::str::from_utf8(&output.stdout)
            .map_err(|_| ManagerError::Rejected("invalid_package", "version output is not UTF-8"))?
            .split_whitespace()
            .any(|part| {
                part == selection.version
                    || (selection.relative_executable.ends_with("opencode")
                        && part.strip_prefix('v') == Some(selection.version.as_str()))
            })
    {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "candidate executable did not validate its requested version",
        ));
    }
    Ok(())
}

pub(crate) fn entry_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(ManagerError::Io {
            context: "cannot inspect managed path",
            source,
        }),
    }
}

pub(crate) fn opencode_database(root: &Path, saved: bool) -> Result<rusqlite::Connection> {
    let path = root.join("data/opencode/opencode.db");
    if root.is_symlink()
        || root.join("data").is_symlink()
        || root.join("data/opencode").is_symlink()
        || path.is_symlink()
        || !path.is_file()
    {
        return Err(ManagerError::Rejected(
            "unsafe_path",
            "invalid OpenCode database",
        ));
    }
    crate::sqlite::readonly(&path, saved)
}
fn launcher_script(environment: &Environment, tool: Tool) -> Option<String> {
    let command = match tool {
        Tool::Pi => {
            r#"export PI_SKIP_VERSION_CHECK=1 PI_CODING_AGENT_DIR="$HOME/.pi/agent"
exec "$HOME/.local/bin/.aim-pi" "$@""#
        }
        Tool::Opencode => {
            r#"base="$HOME/.opencode-managed"
export XDG_CONFIG_HOME="$base/config" XDG_STATE_HOME="$base/state"
export XDG_DATA_HOME="$base/data" XDG_CACHE_HOME="$base/cache" OPENCODE_DISABLE_AUTOUPDATE=1
exec "$HOME/.local/bin/.aim-opencode" --standalone "$@""#
        }
        _ => return None,
    };
    let home = environment
        .path("/root")
        .to_string_lossy()
        .replace('\'', "'\\''");
    Some(format!("#!/bin/sh\nexport HOME='{home}'\n{command}\n"))
}

fn check_launcher(path: &Path, script: &str) -> Result<()> {
    let meta = path.symlink_metadata().context("missing agent launcher")?;
    if !meta.is_file()
        || meta.len() != script.len() as u64
        || meta.mode() & 0o7777 != 0o700
        || fs::read(path).context("cannot verify launcher")? != script.as_bytes()
    {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "expected an unmodified manager launcher",
        ));
    }
    Ok(())
}

pub(crate) fn check_state_directory(environment: &Environment, tool: Tool) -> Result<()> {
    let state = environment.path("/root").join(tool.persistence().state);
    match state.symlink_metadata() {
        Ok(metadata) if metadata.is_symlink() => Err(ManagerError::Rejected(
            "linked_agent_home",
            "Agent home is a symbolic link. Preserve the target and migrate to a RAM directory before setup.",
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(ManagerError::Io {
            context: "cannot inspect agent home",
            source,
        }),
    }
}

pub(crate) fn inspect_live(environment: &Environment, tool: Tool) -> Result<PackageSelection> {
    if let Some(script) = launcher_script(environment, tool) {
        check_launcher(&environment.path(tool.launcher()), &script)?;
    }
    inspect_root(&environment.path("/root"), tool)
}

pub(crate) fn inspect_root(root: &Path, tool: Tool) -> Result<PackageSelection> {
    let live = root.join(tool.persistence().state);
    if !fs::symlink_metadata(&live)
        .context("live source is missing")?
        .is_dir()
    {
        return Err(ManagerError::Rejected(
            "missing_source",
            "live source must be a real RAM directory",
        ));
    }
    if tool.wrapped()
        && live
            .ancestors()
            .take_while(|p| *p != root)
            .any(Path::is_symlink)
    {
        return Err(ManagerError::Rejected("unsafe_path", "linked agent state"));
    }
    let selected = root
        .join(".local/bin")
        .join(tool.selection_name())
        .canonicalize()
        .context("tool launcher is missing or broken")?;
    let relative_executable = selected
        .strip_prefix(root)
        .map_err(|_| {
            ManagerError::Rejected(
                "invalid_package",
                "launcher resolves outside managed RAM state",
            )
        })?
        .to_owned();
    let version = tool.adapter().layout.version(&selected)?;
    let selection = PackageSelection {
        version,
        relative_executable,
    };
    validate_payload(root, root, tool, &selection)?;
    Ok(selection)
}

pub(crate) fn validate_payload(
    root: &Path,
    live_root: &Path,
    tool: Tool,
    selection: &PackageSelection,
) -> Result<()> {
    validate_state(root, live_root, tool)?;
    validate_package(root, tool, selection)
}

pub(crate) fn validate_state(root: &Path, live_root: &Path, tool: Tool) -> Result<()> {
    if !fs::symlink_metadata(root.join(tool.persistence().state))
        .context("state directory is missing")?
        .is_dir()
    {
        return Err(ManagerError::Rejected(
            "missing_source",
            "expected a real state directory",
        ));
    }
    let configuration_paths = tool.persistence().configuration;
    for relative in configuration_paths {
        let path = root.join(relative);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => {
                return Err(ManagerError::Io {
                    context: "cannot inspect required configuration",
                    source,
                });
            }
        };
        if metadata.file_type().is_symlink() {
            let target =
                fs::read_link(&path).context("cannot inspect external configuration link")?;
            let target = if target.is_absolute() {
                if target.starts_with(live_root.join(tool.persistence().state)) {
                    root.join(
                        target
                            .strip_prefix(live_root)
                            .expect("managed state target"),
                    )
                } else {
                    target
                }
            } else if path
                .try_exists()
                .context("cannot inspect staged configuration target")?
            {
                path.clone()
            } else {
                live_root
                    .join(relative)
                    .parent()
                    .expect("configuration parent")
                    .join(target)
            };
            if !target
                .try_exists()
                .context("cannot inspect external configuration target")?
            {
                return Err(ManagerError::Rejected(
                    "missing_external_target",
                    "required external configuration target is missing",
                ));
            }
            continue;
        }
        let contents = fs::read_to_string(path).context("cannot read required configuration")?;
        if relative.ends_with(".toml") {
            let _: toml_edit::DocumentMut = contents.parse()?;
        } else {
            let _: serde_json::Value = serde_json::from_str(&contents)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_package(
    root: &Path,
    tool: Tool,
    selection: &PackageSelection,
) -> Result<()> {
    let mut directory = root.to_owned();
    for part in Path::new(tool.persistence().package).iter() {
        directory.push(part);
        if !fs::symlink_metadata(&directory)
            .context("package directory is missing")?
            .is_dir()
        {
            return Err(ManagerError::Rejected(
                "invalid_package",
                "package directory must be local",
            ));
        }
    }
    if selection.relative_executable.is_absolute()
        || selection
            .relative_executable
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "unsafe package selection",
        ));
    }
    let package_root = root.join(tool.adapter().releases);
    let package_root = package_root
        .canonicalize()
        .context("package releases are missing")?;
    if !package_root.starts_with(
        directory
            .canonicalize()
            .context("cannot resolve package tree")?,
    ) {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "releases escape the package tree",
        ));
    }
    let binary = root
        .join(&selection.relative_executable)
        .canonicalize()
        .context("selected executable is missing")?;
    if !binary.starts_with(&package_root) {
        return Err(ManagerError::Rejected(
            "invalid_package",
            "package selection escapes managed releases",
        ));
    }
    tool.adapter().layout.validate(&binary, selection)?;
    let tree = directory
        .canonicalize()
        .context("cannot resolve selected package")?;
    for path in walk(&tree)? {
        if fs::symlink_metadata(&path)
            .context("cannot inspect package link")?
            .file_type()
            .is_symlink()
            && !path
                .canonicalize()
                .context("package has a broken link")?
                .starts_with(if path.starts_with(&package_root) {
                    &package_root
                } else {
                    &tree
                })
        {
            return Err(ManagerError::Rejected(
                "invalid_package",
                "package link resolves outside the cached package",
            ));
        }
    }
    Ok(())
}

fn trailing_slash(path: &Path) -> OsString {
    let mut value = path.as_os_str().to_os_string();
    value.push("/");
    value
}
pub(crate) fn transfer(
    environment: &Environment,
    source: &Path,
    destination: &Path,
    excludes: &[&str],
    deadline: Instant,
) -> Result<()> {
    transfer_with_basis(environment, source, destination, excludes, None, deadline)
}

fn transfer_with_basis(
    environment: &Environment,
    source: &Path,
    destination: &Path,
    excludes: &[&str],
    basis: Option<&Path>,
    deadline: Instant,
) -> Result<()> {
    private_directory(destination)?;
    let mut arguments: Vec<OsString> = ["-a", "--no-devices", "--no-specials"]
        .iter()
        .map(OsString::from)
        .collect();
    if let Some(previous) = basis {
        arguments.push("--checksum".into());
        arguments.push("--chmod=Du=rwx,Dgo=,Fu=rwX,Fgo=".into());
        let mut option = OsString::from("--link-dest=");
        option.push(previous);
        arguments.push(option);
    }
    arguments.extend(
        excludes
            .iter()
            .map(|exclude| OsString::from(format!("--exclude={exclude}"))),
    );
    arguments.extend([
        OsString::from("--"),
        trailing_slash(source),
        trailing_slash(destination),
    ]);
    process::run_checked(environment, "rsync", &arguments, deadline)?;
    Ok(())
}

pub(crate) fn database_paths(root: &Path) -> Result<Vec<PathBuf>> {
    use std::io::Read;
    let mut databases = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).context("cannot enumerate database sources")? {
            let entry = entry.context("cannot inspect database source")?;
            let path = entry.path();
            if ["packages", "log", "tmp", ".tmp"]
                .iter()
                .any(|name| path == root.join(name))
            {
                continue;
            }
            let metadata =
                fs::symlink_metadata(&path).context("cannot inspect database source type")?;
            if metadata.is_dir() {
                pending.push(path);
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let mut header = [0; 16];
            let length = fs::File::open(&path)
                .context("cannot open database candidate")?
                .read(&mut header)
                .context("cannot inspect database signature")?;
            let recognized_name = path.extension().is_some_and(|extension| {
                ["sqlite", "sqlite3", "db"]
                    .iter()
                    .any(|suffix| extension == *suffix)
            });
            if recognized_name || (length == 16 && &header == b"SQLite format 3\0") {
                databases.push(path);
            }
        }
    }
    databases.sort();
    Ok(databases)
}

fn sensitive_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["json", "jsonl", "toml", "sqlite", "sqlite3", "db"]
            .iter()
            .any(|suffix| extension == *suffix)
    })
}

fn protect_live_file(path: &Path, metadata: &fs::Metadata) -> Result<()> {
    if !metadata.is_file() || metadata.mode() & 0o7777 == 0o600 {
        return Ok(());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .context("cannot open live state for permission repair")?;
    let current = file
        .metadata()
        .context("cannot inspect live file permissions")?;
    if current.dev() != metadata.dev() || current.ino() != metadata.ino() || current.nlink() != 1 {
        return Err(ManagerError::Rejected(
            "shared_permissions",
            "cannot change permissions on a replaced or shared live file",
        ));
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .context("cannot protect live state")
}

pub(crate) fn capture_state(
    environment: &Environment,
    encrypt: bool,
    tool: Tool,
    destination: &Path,
    basis: Option<&Path>,
    deadline: Instant,
) -> Result<()> {
    let spec = tool.persistence();
    let root = environment.path("/root");
    let live = root.join(spec.state);
    let mut runtime_exclusions = Vec::new();
    let state_entries = walk_excluding(&live, Some(&root.join(spec.package)))?;
    for path in &state_entries {
        let metadata = fs::symlink_metadata(path).context("cannot inspect live state entry")?;
        if path.parent() == Some(live.as_path())
            && (sensitive_file(path)
                || (spec.sqlite
                    && ["-shm", "-wal", "-journal"].iter().any(|suffix| {
                        path.as_os_str()
                            .as_encoded_bytes()
                            .ends_with(suffix.as_bytes())
                    })))
        {
            protect_live_file(path, &metadata)?;
        }
        if metadata.is_symlink() {
            let target = fs::read_link(path).context("cannot inspect runtime link target")?;
            if target.starts_with(environment.path("/tmp"))
                || target.starts_with(environment.path("/run"))
                || (environment.fixture
                    && !target.starts_with(environment.path("/"))
                    && (target.starts_with("/tmp") || target.starts_with("/run")))
            {
                runtime_exclusions
                    .push(exclude_path(path.strip_prefix(&live).expect("live link"))?);
            }
        }
    }
    let omit = if encrypt {
        spec.credential.map(Path::new)
    } else {
        None
    };
    let mut exclusions = runtime_exclusions;
    if let Some(path) = omit {
        exclusions.push(exclude_path(path.strip_prefix(spec.state).map_err(
            |_| ManagerError::Rejected("invalid_settings", "credential outside agent state"),
        )?)?);
    }
    exclusions.push(format!("/{}", crate::sessions::FILE));
    exclusions.push(format!("/{}*", crate::sessions::TEMP_PREFIX));
    if let Ok(relative) = Path::new(spec.package).strip_prefix(spec.state) {
        exclusions.push(exclude_path(relative)?);
    }
    exclusions.extend(spec.exclusions.iter().map(|value| value.to_string()));
    exclusions.extend(["*.pid", "*.sock", "*.lock", "*.lock.d"].map(String::from));
    for relative in spec.extra_files {
        let source = root.join(relative);
        match fs::symlink_metadata(&source) {
            Ok(metadata) => {
                protect_live_file(&source, &metadata)?;
                copy_entry(&source, &destination.join(relative))?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(ManagerError::Io {
                    context: "cannot inspect extra state file",
                    source,
                });
            }
        }
    }
    let databases = if spec.sqlite {
        database_paths(&live)?
    } else {
        Vec::new()
    };
    if spec.sqlite {
        exclusions.extend(
            [
                "*.sqlite",
                "*.sqlite3",
                "*.db",
                "*-wal",
                "*-shm",
                "*-journal",
            ]
            .map(String::from),
        );
        for database in &databases {
            exclusions.push(exclude_path(
                database.strip_prefix(&live).expect("database is rooted"),
            )?);
        }
    }
    transfer_with_basis(
        environment,
        &live,
        &destination.join(spec.state),
        &exclusions.iter().map(String::as_str).collect::<Vec<_>>(),
        basis,
        deadline,
    )?;
    crate::sessions::snapshot(environment, tool, destination)?;
    if spec.sqlite {
        if database_paths(&live)? != databases {
            return Err(ManagerError::Rejected(
                "database_set_changed",
                "database inventory changed during backup; retry with a stable inventory",
            ));
        }
        for source in &databases {
            let relative = source
                .strip_prefix(&root)
                .expect("database within live root");
            if Some(relative) == omit {
                continue;
            }
            let target = destination.join(relative);
            if entry_exists(&target)? {
                return Err(ManagerError::Rejected(
                    "database_overlap",
                    "database already exists in staging",
                ));
            }
            sqlite::backup_database(source, &target, deadline)?;
        }
        let expected: Vec<_> = databases
            .iter()
            .map(|path| path.strip_prefix(&root).expect("database root").to_owned())
            .filter(|p| Some(p.as_path()) != omit)
            .collect();
        let captured: Vec<_> = database_paths(&destination.join(spec.state))?
            .iter()
            .map(|path| {
                path.strip_prefix(destination)
                    .expect("snapshot database root")
                    .to_owned()
            })
            .collect();
        if database_paths(&live)? != databases || expected != captured {
            return Err(ManagerError::Rejected(
                "database_set_changed",
                "database inventory changed during backup; retry with a stable inventory",
            ));
        }
        for path in state_entries {
            if path.is_symlink()
                && path.extension().is_some_and(|extension| {
                    ["sqlite", "sqlite3", "db"]
                        .iter()
                        .any(|suffix| extension == *suffix)
                })
            {
                let relative = path.strip_prefix(&live).expect("live database link");
                let excluded = exclude_path(relative)?;
                if !exclusions.contains(&excluded) {
                    copy_entry(&path, &destination.join(spec.state).join(relative))?;
                }
            }
        }
    }
    protect_state(destination)?;
    validate_state(destination, &root, tool)
}

pub(crate) fn copy_package(
    environment: &Environment,
    tool: Tool,
    source: &Path,
    destination: &Path,
    selection: &PackageSelection,
    deadline: Instant,
) -> Result<()> {
    let relative = tool.persistence().package;
    transfer(
        environment,
        &source.join(relative),
        &destination.join(relative),
        &[],
        deadline,
    )?;
    normalize_package_links(source, destination, tool)?;
    protect_state(destination)?;
    validate_package(destination, tool, selection)
}

fn relative_link(parent: &Path, target: &Path) -> PathBuf {
    let parent: Vec<_> = parent.components().collect();
    let target: Vec<_> = target.components().collect();
    let common = parent
        .iter()
        .zip(&target)
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();
    for _ in common..parent.len() {
        relative.push("..");
    }
    for component in &target[common..] {
        relative.push(component.as_os_str());
    }
    relative
}

fn normalize_package_links(source_root: &Path, destination: &Path, tool: Tool) -> Result<()> {
    let relative = tool.persistence().package;
    let canonical_source = source_root
        .canonicalize()
        .context("cannot resolve package source")?;
    let source_package = source_root
        .join(relative)
        .canonicalize()
        .context("source package is missing")?;
    for path in walk(&destination.join(relative))? {
        if !fs::symlink_metadata(&path)
            .context("cannot inspect package selection")?
            .file_type()
            .is_symlink()
        {
            continue;
        }
        let source = source_root.join(path.strip_prefix(destination).expect("staging path rooted"));
        let selected = source
            .canonicalize()
            .context("package has a dangling source link")?;
        if !selected.starts_with(&source_package) {
            return Err(ManagerError::Rejected(
                "invalid_package",
                "package source link escapes its package tree",
            ));
        }
        let staged_target =
            destination.join(selected.strip_prefix(&canonical_source).map_err(|_| {
                ManagerError::Rejected("invalid_package", "package target is outside live root")
            })?);
        fs::remove_file(&path).context("cannot normalize staged package link")?;
        symlink(
            relative_link(path.parent().expect("link parent"), &staged_target),
            path,
        )
        .context("cannot create staged package link")?;
    }
    Ok(())
}

pub(crate) fn protect_state(root: &Path) -> Result<()> {
    for path in walk(root)? {
        let metadata = fs::symlink_metadata(&path).context("cannot inspect state permissions")?;
        if metadata.file_type().is_symlink() {
            continue;
        }
        let sensitive = sensitive_file(&path);
        let mode =
            if metadata.is_dir() || (!sensitive && metadata.permissions().mode() & 0o111 != 0) {
                0o700
            } else {
                0o600
            };
        if metadata.mode() & 0o7777 == mode {
            continue;
        }
        if metadata.is_file() && metadata.nlink() > 1 {
            return Err(ManagerError::Rejected(
                "shared_permissions",
                "cannot change permissions on a shared state file",
            ));
        }
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .context("cannot protect sensitive state")?;
    }
    Ok(())
}

pub(crate) fn copy_entry(source: &Path, destination: &Path) -> Result<()> {
    private_directory(destination.parent().ok_or(ManagerError::Rejected(
        "unsafe_path",
        "state file has no parent",
    ))?)?;
    let metadata = fs::symlink_metadata(source).context("required state file is missing")?;
    if metadata.file_type().is_symlink() {
        if destination.symlink_metadata().is_ok() {
            fs::remove_file(destination).context("cannot replace managed link")?;
        }
        symlink(
            fs::read_link(source).context("cannot read state link")?,
            destination,
        )
        .context("cannot preserve state link")?;
    } else {
        let temporary =
            tempfile::NamedTempFile::new_in(destination.parent().expect("parent checked"))
                .context("cannot stage state file")?;
        fs::copy(source, temporary.path()).context("cannot copy state file")?;
        fs::set_permissions(temporary.path(), fs::Permissions::from_mode(0o600))
            .context("cannot protect state file")?;
        temporary
            .as_file()
            .sync_all()
            .context("cannot sync state file")?;
        temporary
            .persist(destination)
            .map_err(|error| ManagerError::Io {
                context: "cannot publish state file",
                source: error.error,
            })?;
    }
    Ok(())
}

pub(crate) fn install_launchers(
    environment: &Environment,
    tool: Tool,
    selection: &PackageSelection,
) -> Result<()> {
    validate_payload(
        &environment.path("/root"),
        &environment.path("/root"),
        tool,
        selection,
    )?;
    private_directory(&environment.path("/root/.local/bin"))?;
    let launcher = environment.path(tool.launcher());
    let executable = environment
        .path("/root")
        .join(&selection.relative_executable);
    if let Some(script) = launcher_script(environment, tool) {
        let convenient = environment.path(format!("/usr/local/bin/{}", tool.name()));
        if entry_exists(&convenient)? && fs::read_link(&convenient).ok().as_ref() != Some(&launcher)
        {
            return Err(ManagerError::Rejected(
                "needs_attention",
                "existing agent launcher is not managed",
            ));
        }
        let selector = launcher.with_file_name(tool.selection_name());
        if entry_exists(&selector)? && !selector.is_symlink() {
            return Err(ManagerError::Rejected(
                "needs_attention",
                "existing agent selection is not managed",
            ));
        }
        if entry_exists(&launcher)? {
            check_launcher(&launcher, &script)?
        } else {
            use std::io::Write;
            let mut staged =
                tempfile::NamedTempFile::new_in(launcher.parent().expect("launcher directory"))
                    .context("cannot stage launcher")?;
            staged
                .write_all(script.as_bytes())
                .context("cannot write launcher")?;
            staged
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))
                .context("cannot protect launcher")?;
            staged
                .persist_noclobber(&launcher)
                .map_err(|e| ManagerError::Io {
                    context: "cannot install launcher",
                    source: e.error,
                })?;
        }
    }
    replace_link(
        &launcher,
        &environment.path(format!("/usr/local/bin/{}", tool.name())),
    )?;
    let selector = launcher.with_file_name(tool.selection_name());
    tool.adapter()
        .layout
        .activate(environment, &executable, &selector)?;
    if inspect_live(environment, tool)? != *selection {
        return Err(ManagerError::Rejected(
            "selection_changed",
            "launcher does not select the validated release",
        ));
    }
    Ok(())
}

pub(crate) fn replace_link(target: &Path, path: &Path) -> Result<()> {
    if fs::read_link(path).is_ok_and(|existing| existing == target) {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or(ManagerError::Rejected("unsafe_path", "link has no parent"))?;
    fs::create_dir_all(parent).context("cannot create launcher parent")?;
    let temporary = tempfile::tempdir_in(parent).context("cannot stage package selector")?;
    let staged = temporary.path().join("link");
    symlink(target, &staged).context("cannot stage package selector")?;
    fs::rename(staged, path).context("cannot publish package selector")
}

pub(crate) fn merge_json(
    persisted: serde_json::Value,
    live: serde_json::Value,
) -> serde_json::Value {
    match (persisted, live) {
        (serde_json::Value::Object(mut persisted), serde_json::Value::Object(live)) => {
            for (key, value) in live {
                let merged = match persisted.remove(&key) {
                    Some(previous) => merge_json(previous, value),
                    None => value,
                };
                persisted.insert(key, merged);
            }
            serde_json::Value::Object(persisted)
        }
        (_, live) => live,
    }
}

pub(crate) fn merge_history(persisted: &str, live: &str) -> String {
    let mut seen = HashSet::new();
    let mut result = String::new();
    for line in persisted.lines().chain(live.lines()) {
        if seen.insert(line) {
            result.push_str(line);
            result.push('\n');
        }
    }
    result
}

pub(crate) fn active_tool(environment: &Environment, tool: Tool) -> Result<bool> {
    Ok(!running_processes(environment, tool)?.is_empty())
}

pub(crate) fn running_processes(
    environment: &Environment,
    tool: Tool,
) -> Result<Vec<(crate::process::ProcessIdentity, PathBuf)>> {
    let prefix = environment.path(tool.adapter().process_root);
    let mut processes = Vec::new();
    for entry in fs::read_dir("/proc").context("cannot inspect active tool processes")? {
        let entry = entry.context("cannot inspect process entry")?;
        if entry
            .file_name()
            .to_str()
            .and_then(|value| value.parse::<u32>().ok())
            .is_none()
        {
            continue;
        }
        if !entry
            .metadata()
            .is_ok_and(|metadata| metadata.uid() == rustix::process::geteuid().as_raw())
        {
            continue;
        }
        match fs::read_link(entry.path().join("exe")) {
            Ok(executable) if executable.starts_with(&prefix) => {
                let identifier = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse().ok())
                    .expect("numeric process directory");
                match crate::process::identity(identifier) {
                    Ok(identity) => processes.push((identity, executable)),
                    Err(error) if error.code() == "process_gone" => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(_) => {}
            Err(error)
                if [
                    std::io::ErrorKind::NotFound,
                    std::io::ErrorKind::PermissionDenied,
                ]
                .contains(&error.kind()) => {}
            Err(source) => {
                return Err(ManagerError::Io {
                    context: "cannot inspect active executable",
                    source,
                });
            }
        }
    }
    Ok(processes)
}

fn exclude_path(relative: &Path) -> Result<String> {
    let relative = relative.to_str().ok_or(ManagerError::Rejected(
        "invalid_state",
        "state path is not UTF-8",
    ))?;
    let mut escaped = String::from("/");
    for character in relative.chars() {
        if ['\\', '[', ']', '*', '?'].contains(&character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    Ok(escaped)
}
