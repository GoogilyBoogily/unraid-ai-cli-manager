use super::*;
use crate::operations::version_numbers;

const STALE: ManagerError = ManagerError::Rejected(
    "update_changed",
    "review retained releases and the current selection again",
);

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Updates {
    #[serde(default)]
    owned: Vec<(String, bool)>,
    previous: Vec<(PackageSelection, String)>,
    pending: Vec<(String, String)>,
    pub(crate) failed: Option<String>,
}

impl Updates {
    pub(crate) fn read(root: &Path) -> Result<Self> {
        let path = root.join("updates.json");
        if !tools::entry_exists(&path)? {
            return Ok(Self::default());
        }
        if !path
            .symlink_metadata()
            .context("cannot inspect update journal")?
            .is_file()
        {
            return Err(STALE);
        }
        let state: Self =
            serde_json::from_slice(&fs::read(path).context("cannot read update journal")?)?;
        if state
            .owned
            .iter()
            .any(|(v, _)| version_numbers(v).is_none())
            || state.previous.len() > 2
            || state
                .previous
                .iter()
                .any(|(p, id)| version_numbers(&p.version).is_none() || !valid_identifier(id))
            || state
                .pending
                .iter()
                .any(|(version, id)| version_numbers(version).is_none() || !valid_identifier(id))
            || state
                .failed
                .as_ref()
                .is_some_and(|v| version_numbers(v).is_none())
        {
            return Err(STALE);
        }
        Ok(state)
    }
    pub(super) fn retained(&self) -> impl Iterator<Item = String> + '_ {
        self.previous.iter().map(|(_, id)| id.clone())
    }
    pub(crate) fn full(&self) -> bool {
        self.pending.len() >= 2
    }
    pub(crate) fn protects(&self, id: &str) -> bool {
        self.pending.iter().any(|(_, point)| point == id)
    }
    pub(crate) fn save(&self, root: &Path) -> Result<()> {
        replace_json(&root.join("updates.json"), self)
    }
    pub(crate) fn prepare(
        &mut self,
        before: &Manifest,
        version: &str,
        rollback: bool,
    ) -> Result<()> {
        let current = &before.package;
        self.previous
            .retain(|(p, _)| p.version != current.version && p.version != version);
        self.previous.insert(
            0,
            (
                current.clone(),
                before.package_identifier.clone().ok_or(STALE)?,
            ),
        );
        self.previous.truncate(2);
        if self.pending.len() >= 3 {
            return Err(ManagerError::Rejected(
                "acceptance_required",
                "accept the saved rollback before switching again",
            ));
        }
        self.pending
            .push((version.to_owned(), before.generation_identifier.clone()));
        self.failed = rollback.then(|| current.version.clone());
        Ok(())
    }
    pub(crate) fn rollback(
        &self,
        root: &Path,
        tool: Tool,
        version: &str,
    ) -> Result<(PathBuf, PackageSelection)> {
        let (p, id) = self
            .previous
            .iter()
            .find(|(p, _)| p.version == version)
            .ok_or(STALE)?;
        let packages = root.join("packages");
        let source = packages.join(id);
        for dir in [&packages, &source] {
            if !dir
                .symlink_metadata()
                .context("retained package missing")?
                .is_dir()
            {
                return Err(STALE);
            }
        }
        if usage::regular_json(&source.join("owner.json"))?
            != json!({"manager":"ai-cli-manager","tool":tool,"identifier":id})
        {
            return Err(STALE);
        }
        tools::validate_package(&source, tool, p)?;
        Ok((source, p.clone()))
    }
    pub(super) fn summary(&self) -> Value {
        json!({"acceptance_required":self.full(),"previous":self.previous.iter().map(|(p,_)|&p.version).collect::<Vec<_>>(),"pending":self.pending.iter().map(|(v,_)|v).collect::<Vec<_>>(),"failed":self.failed})
    }
}

pub(crate) fn accept(
    environment: &Environment,
    tool: Tool,
    version: &str,
) -> Result<OperationOutcome> {
    let lease = StorageLease::acquire(environment, tool, false)?;
    let root = lease.root();
    let mut updates = Updates::read(&root)?;
    let (_, current) = selected(environment, &lease, tool, "current", true)?.ok_or(STALE)?;
    if current.package.version != version
        || tools::inspect_live(environment, tool)? != current.package
        || updates.pending.is_empty()
    {
        return Err(STALE);
    }
    updates.pending.clear();
    updates.save(&root)?;
    Ok(OperationOutcome::unchanged(json!({"accepted":version})))
}

impl Updates {
    pub(crate) fn own(&mut self, version: &str, daemon: bool) {
        let entry = (version.to_owned(), daemon);
        if !self.owned.contains(&entry) {
            self.owned.push(entry)
        }
    }

    pub(crate) fn retire(
        &mut self,
        env: &Environment,
        tool: Tool,
        root: &Path,
        current: &PackageSelection,
    ) -> Result<()> {
        if tools::inspect_live(env, tool)? != *current {
            return Err(STALE);
        }
        let running = tools::running_processes(env, tool)?;
        let mut retained = Vec::new();
        for (version, daemon) in &self.owned {
            if current.version == *version
                || self.previous.iter().any(|(p, _)| p.version == *version)
            {
                retained.push((version.clone(), *daemon));
                continue;
            }
            let (directory, name) = match (tool, daemon) {
                (Tool::Claude | Tool::Pi | Tool::Opencode, false) => (
                    env.path("/root").join(tool.adapter().releases),
                    version.clone(),
                ),
                (Tool::Claude | Tool::Pi | Tool::Opencode, true) => return Err(STALE),
                (Tool::Codex, _) => {
                    let base = if *daemon {
                        env.path("/root/.codex/packages/app-server-daemon")
                    } else {
                        env.path("/root/.codex/packages/standalone")
                    };
                    (
                        base.join("releases"),
                        format!("{version}-x86_64-unknown-linux-musl"),
                    )
                }
            };
            let path = directory.join(name);
            if !tools::entry_exists(&path)? {
                continue;
            }
            if path
                .canonicalize()
                .context("cannot check obsolete package")?
                != path
            {
                return Err(STALE);
            }
            if running.iter().any(|(_, exe)| exe.starts_with(&path))
                || (tool == Tool::Codex
                    && directory
                        .parent()
                        .ok_or(STALE)?
                        .join("current")
                        .canonicalize()
                        .ok()
                        .is_none_or(|selected| selected == path))
            {
                retained.push((version.clone(), *daemon));
                continue;
            }
            if tool == Tool::Claude {
                fs::remove_file(path).context("cannot retire managed executable")?;
            } else {
                fs::remove_dir_all(path).context("cannot retire managed package")?;
            }
        }
        self.owned = retained;
        self.save(root)
    }
}
