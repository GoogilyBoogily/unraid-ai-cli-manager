use super::{StorageLease, finish_publication, selected, valid_identifier};
use crate::{
    configuration::read_optional,
    domain::{CleanupKind, Context, ManagerError, OperationOutcome, Result, Tool},
    environment::Environment,
    tools,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
};

const STALE: ManagerError = ManagerError::Rejected(
    "storage_changed",
    "refresh storage usage and confirm the selected item again",
);

fn regular_json(path: &Path) -> Result<Value> {
    if !path
        .symlink_metadata()
        .context("cannot inspect ownership record")?
        .is_file()
    {
        return Err(STALE);
    }
    Ok(serde_json::from_slice(
        &fs::read(path).context("cannot read ownership record")?,
    )?)
}

fn obsolete_packages(root: &Path, tool: Tool) -> Result<Vec<String>> {
    let mut referenced = HashSet::new();
    for entry in fs::read_dir(root.join("generations")).context("cannot read generations")? {
        let entry = entry.context("cannot inspect generation")?;
        if !entry
            .file_type()
            .context("cannot inspect generation type")?
            .is_dir()
        {
            return Ok(Vec::new());
        }
        let manifest = regular_json(&entry.path().join("manifest.json"))?;
        if manifest["manager"] != "ai-cli-manager" || manifest["tool"] != tool.name() {
            return Ok(Vec::new());
        }
        if let Some(identifier) = manifest["package_identifier"].as_str() {
            referenced.insert(identifier.to_owned());
        }
    }
    let packages = root.join("packages");
    let mut candidates = Vec::new();
    if !tools::entry_exists(&packages)? {
        return Ok(candidates);
    }
    if !packages
        .symlink_metadata()
        .context("cannot inspect package cache")?
        .is_dir()
    {
        return Err(STALE);
    }
    for entry in fs::read_dir(packages).context("cannot read cache")? {
        let entry = entry.context("cannot inspect cache entry")?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !valid_identifier(&name)
            || referenced.contains(&name)
            || !entry
                .file_type()
                .context("cannot inspect package type")?
                .is_dir()
        {
            continue;
        }
        let owner = entry.path().join("owner.json");
        if tools::entry_exists(&owner)?
            && regular_json(&owner)?
                == json!({"manager":"ai-cli-manager","tool":tool,"identifier":name})
        {
            candidates.push(name)
        }
    }
    candidates.sort();
    Ok(candidates)
}

fn legacy_identifier(environment: &Environment, tool: Tool, root: &Path) -> Result<Option<String>> {
    let backup = root.join("legacy-migration-backup");
    if !tools::entry_exists(&backup)?
        || !backup
            .symlink_metadata()
            .context("cannot inspect legacy folder")?
            .is_dir()
    {
        return Ok(None);
    }
    let journal = environment.path(format!(
        "/boot/config/plugins/ai-cli-manager/migration-{}.json",
        tool.name()
    ));
    let Some(bytes) = read_optional(&journal)? else {
        return Ok(None);
    };
    let record: Value = serde_json::from_slice(&bytes)?;
    if record["phase"] != "Committed" || record["tool"] != tool.name() {
        return Ok(None);
    }
    let Some(policy) = record["policy_file"].as_str() else {
        return Ok(None);
    };
    if !policy.starts_with("policy-")
        || !policy.ends_with(".json")
        || policy.contains('/')
        || !tools::entry_exists(&backup.join(policy))?
    {
        return Ok(None);
    }
    for entry in fs::read_dir(backup).context("cannot inspect legacy files")? {
        let entry = entry.context("cannot read legacy entry")?;
        let name = entry.file_name();
        if name != policy
            && !record["legacy_entries"]
                .as_array()
                .is_some_and(|entries| entries.iter().any(|item| item.as_str() == name.to_str()))
        {
            return Ok(None);
        }
    }
    Ok(Some(policy.to_owned()))
}

fn measure(root: &Path) -> Result<(u64, u64)> {
    let mut sizes = HashMap::new();
    let mut shared = 0u64;
    for path in tools::walk(root)? {
        let metadata = path
            .symlink_metadata()
            .context("cannot measure stored file")?;
        if metadata.is_file()
            && sizes
                .insert((metadata.dev(), metadata.ino()), metadata.len())
                .is_some()
        {
            shared = shared.saturating_add(metadata.len())
        }
    }
    Ok((
        sizes
            .values()
            .fold(0u64, |total, size| total.saturating_add(*size)),
        shared,
    ))
}

pub(crate) fn usage(environment: &Environment, tool: Tool) -> Result<OperationOutcome> {
    let lease = StorageLease::acquire(environment, tool, false)?;
    let root = lease.root();
    finish_publication(&root)?;
    let (_, current) = selected(environment, &lease, tool, "current", true)?.ok_or(STALE)?;
    let previous = selected(environment, &lease, tool, "previous", true)?
        .map(|(_, manifest)| manifest.generation_identifier)
        .filter(|id| {
            Some(id) == current.predecessor_identifier.as_ref()
                && id != &current.generation_identifier
        });
    let (stored, shared) = measure(&root)?;
    let packages = if super::recovery_warning(&root)?.is_some() {
        Vec::new()
    } else {
        obsolete_packages(&root, tool)?
    };
    Ok(OperationOutcome::unchanged(
        json!({"stored_bytes":stored,"shared_bytes":shared,"previous":previous,"packages":packages,"legacy":legacy_identifier(environment,tool,&root)?}),
    ))
}

pub(crate) fn cleanup(
    environment: &Environment,
    tool: Tool,
    kind: CleanupKind,
    identifier: &str,
) -> Result<OperationOutcome> {
    let lease = StorageLease::acquire(environment, tool, false)?;
    let root = lease.root();
    finish_publication(&root)?;
    let (_, current) = selected(environment, &lease, tool, "current", true)?.ok_or(STALE)?;
    let target = match kind {
        CleanupKind::Previous => {
            let (path, previous) =
                selected(environment, &lease, tool, "previous", true)?.ok_or(STALE)?;
            if identifier != previous.generation_identifier
                || current.predecessor_identifier.as_deref() != Some(identifier)
                || identifier == current.generation_identifier
            {
                return Err(STALE);
            }
            fs::remove_file(root.join("previous")).context("cannot retire previous selector")?;
            path
        }
        CleanupKind::Package => {
            if super::recovery_warning(&root)?.is_some()
                || !obsolete_packages(&root, tool)?
                    .iter()
                    .any(|name| name == identifier)
            {
                return Err(STALE);
            }
            root.join("packages").join(identifier)
        }
        CleanupKind::Legacy => {
            if legacy_identifier(environment, tool, &root)?.as_deref() != Some(identifier) {
                return Err(STALE);
            }
            root.join("legacy-migration-backup")
        }
    };
    fs::remove_dir_all(&target).context("cannot complete confirmed cleanup")?;
    fs::File::open(target.parent().ok_or(STALE)?)
        .context("cannot open cleanup parent")?
        .sync_all()
        .context("cannot sync confirmed cleanup")?;
    lease
        .directory
        .sync_all()
        .context("cannot sync storage after cleanup")?;
    Ok(OperationOutcome::unchanged(json!({"cleaned":true})))
}
