use super::*;
use serde::{Deserialize, Serialize};
use std::os::unix::fs::OpenOptionsExt;

const MAX: u64 = 16 * 1024 * 1024;
const INVALID: ManagerError = ManagerError::Rejected(
    "herdr_inventory",
    "invalid Core identity, documents or configuration. Check the private state before retrying",
);
const ID: &str = "state/herdr-core/aim/core.json";
const DOCS: &str = "state/herdr-core/aim/docs.json";
const CONFIG: &str = "config/herdr-core/config.toml";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: String,
    identity: Value,
    documents: Option<Value>,
    config: Option<String>,
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    if !tools::entry_exists(path)? {
        return Ok(None);
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .context("cannot open Core state")?;
    let meta = file.metadata().context("cannot inspect Core state")?;
    if !meta.is_file()
        || meta.len() > MAX
        || meta.nlink() != 1
        || meta.uid() != rustix::process::geteuid().as_raw()
    {
        return Err(INVALID);
    }
    let mut data = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut data)
        .context("cannot read Core state")?;
    if data.len() as u64 > MAX {
        return Err(INVALID);
    }
    Ok(Some(data))
}

impl Snapshot {
    fn validate(&self) -> Result<()> {
        let identity = self.identity.as_object().ok_or(INVALID)?;
        if self.version != VERSION
            || identity
                .keys()
                .any(|k| !matches!(k.as_str(), "id" | "name" | "machine_id"))
            || !identity
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|v| v.len() == 32 && v.bytes().all(|c| c.is_ascii_hexdigit()))
            || !identity.get("name").is_some_and(Value::is_string)
            || identity.get("machine_id").is_some_and(|v| !v.is_string())
        {
            return Err(INVALID);
        }
        if let Some(docs) = &self.documents {
            for (name, doc) in docs.as_object().ok_or(INVALID)? {
                if name.is_empty()
                    || name.len() > 256
                    || name.chars().any(char::is_control)
                    || doc.as_object().is_none_or(|d| d.len() != 2)
                    || doc["version"].as_u64().is_none()
                    || doc.get("value").is_none()
                {
                    return Err(INVALID);
                }
            }
        }
        if let Some(text) = &self.config {
            let config = text
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| INVALID)?;
            for (key, v) in config.iter() {
                let valid = match key {
                    "notes" | "restore_screen" => v.is_bool(),
                    "detach_key" | "headless" => v.is_str(),
                    "wait_timeout" | "notes_quiet" | "draft_wait" | "history_mb"
                    | "machine_timeout" => v
                        .as_float()
                        .or_else(|| v.as_integer().map(|n| n as f64))
                        .is_some_and(|n| n.is_finite() && n >= 0.0),
                    "shell" => v
                        .as_array()
                        .is_some_and(|a| !a.is_empty() && a.iter().all(|x| x.is_str())),
                    _ => false,
                };
                if !valid {
                    return Err(INVALID);
                }
            }
        }
        Ok(())
    }
}

fn inventory(base: &Path) -> Result<Snapshot> {
    for dir in [
        "state",
        "state/herdr-core",
        "state/herdr-core/aim",
        "config",
        "config/herdr-core",
    ] {
        let path = base.join(dir);
        if tools::entry_exists(&path)?
            && !path
                .symlink_metadata()
                .context("cannot inspect Core home")?
                .is_dir()
        {
            return Err(INVALID);
        }
    }
    let snap = Snapshot {
        version: VERSION.into(),
        identity: serde_json::from_slice(&read(&base.join(ID))?.ok_or(INVALID)?)?,
        documents: read(&base.join(DOCS))?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()?,
        config: read(&base.join(CONFIG))?
            .map(String::from_utf8)
            .transpose()
            .map_err(|_| INVALID)?,
    };
    snap.validate()?;
    Ok(snap)
}

pub(super) fn save(base: &Path, store: &Path) -> Result<()> {
    let snap = inventory(base)?;
    let path = store.join("state.json");
    let bytes = serde_json::to_vec(&snap)?;
    if bytes.len() as u64 > MAX {
        return Err(INVALID);
    }
    if let Some(prior) = read(&path)? {
        let old: Snapshot = serde_json::from_slice(&prior)?;
        old.validate()?;
        if old.identity["id"] != snap.identity["id"] {
            return Err(INVALID);
        }
        if prior == bytes {
            return Ok(());
        }
        environment::replace_bytes(&store.join("previous.json"), &prior)?;
    }
    environment::replace_bytes(&path, &bytes)
}

pub(super) fn restore(base: &Path, store: &Path, install: bool) -> Result<()> {
    let path = base.join("live");
    let saved = read(&store.join("state.json"))?
        .map(|b| serde_json::from_slice::<Snapshot>(&b))
        .transpose()?;
    if let Some(ref snapshot) = saved {
        snapshot.validate()?
    } else if !install || tools::entry_exists(&store.join("previous.json"))? {
        return Err(INVALID);
    }
    if tools::entry_exists(&path)? {
        if !path
            .symlink_metadata()
            .context("cannot inspect Core directory")?
            .is_dir()
        {
            return Err(INVALID);
        }
        if tools::entry_exists(&path.join(ID))? {
            let current = inventory(&path)?;
            if saved
                .as_ref()
                .is_some_and(|s| s.identity["id"] != current.identity["id"])
            {
                return Err(INVALID);
            }
            save(&path, store)?;
            return restore_saved(base, &path, Some(current));
        }
        if !install
            || saved.is_some()
            || fs::read_dir(&path)
                .context("cannot inspect Core runtime")?
                .next()
                .is_some()
        {
            return Err(INVALID);
        }
    }
    restore_saved(base, &path, saved)
}

// Keep runtime-only files out of the next launch, including same-boot retries.
pub(super) fn retire(base: &Path) -> Result<()> {
    let retired = tempfile::Builder::new()
        .prefix("stopped-")
        .tempdir_in(base)
        .context("cannot reserve retired Core directory")?;
    fs::rename(base.join("live"), retired.path()).context("cannot retire Core runtime")?;
    retired
        .close()
        .context("cannot release stopped Core runtime")
}

fn restore_saved(base: &Path, path: &Path, saved: Option<Snapshot>) -> Result<()> {
    if tools::entry_exists(path)? {
        retire(base)?;
    }
    let staging = tempfile::tempdir_in(base).context("cannot stage Core state")?;
    if let Some(snap) = saved {
        environment::write_json(&staging.path().join(ID), &snap.identity)?;
        if let Some(docs) = snap.documents {
            environment::write_json(&staging.path().join(DOCS), &docs)?;
        }
        if let Some(config) = snap.config {
            environment::write_bytes(&staging.path().join(CONFIG), config.as_bytes())?;
        }
        inventory(staging.path())?;
    }
    fs::rename(staging.path(), path).context("cannot restore Core state")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_validated_durable_files_survive_restart() {
        let base = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        let live = base.path().join("live");
        restore(base.path(), store.path(), true).unwrap();
        restore(base.path(), store.path(), true).unwrap();
        fs::write(live.join("unknown"), "preserve").unwrap();
        assert!(restore(base.path(), store.path(), true).is_err());
        fs::rename(live.join("unknown"), base.path().join("unknown")).unwrap();
        let identity = json!({"name":"test","id":"a".repeat(32)});
        environment::write_json(&live.join(ID), &identity).unwrap();
        let docs = json!({"workspace":{"version":1,"value":{"name":"project"}}});
        environment::write_json(&live.join(DOCS), &docs).unwrap();
        environment::write_bytes(&live.join(CONFIG), b"notes = true").unwrap();
        let request = live.join("state/herdr-core/aim/terminals.json");
        fs::write(&request, "do not replay").unwrap();
        save(&live, store.path()).unwrap();
        let path = store.path().join("state.json");
        let saved = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&saved).contains("replay"));
        retire(base.path()).unwrap();
        restore(base.path(), store.path(), false).unwrap();
        assert!(!request.exists());
        let restored = inventory(&live).unwrap();
        assert_eq!(restored.identity, identity);
        assert_eq!(restored.documents, Some(docs));
        assert_eq!(restored.config.unwrap(), "notes = true");
        fs::write(live.join(CONFIG), "unsupported = true").unwrap();
        assert!(save(&live, store.path()).is_err());
        fs::remove_file(live.join(CONFIG)).unwrap();
        std::os::unix::fs::symlink(live.join(ID), live.join(CONFIG)).unwrap();
        assert!(save(&live, store.path()).is_err());
        assert_eq!(fs::read(path).unwrap(), saved);
    }
}
