use super::*;
use std::{fs, path::PathBuf};

pub(super) struct Switch {
    pub(super) created: bool,
    selector: PathBuf,
    before: PathBuf,
    after: PathBuf,
    _lock: fs::File,
}

impl Switch {
    pub(super) fn prepare(
        env: &Environment,
        tool: Tool,
        candidate: &tools::PackageSelection,
        deadline: Instant,
    ) -> Result<Option<Self>> {
        let Some(daemon) = &tool.adapter().daemon else {
            return Ok(None);
        };
        let root = env.path(daemon.root);
        let selector = root.join("current");
        if !tools::entry_exists(&selector)? {
            return Ok(None);
        }
        let releases = root.join("releases");
        for dir in [&root, &releases] {
            if !dir
                .symlink_metadata()
                .context("cannot inspect dedicated daemon")?
                .is_dir()
            {
                return Err(ManagerError::Rejected(
                    "unsafe_path",
                    "daemon releases must be local",
                ));
            }
        }
        let lock = crate::jobs::lock_file(&root.join("install.lock"))?;
        let before = selector
            .read_link()
            .context("cannot read dedicated daemon selector")?;
        if selector
            .canonicalize()
            .context("cannot resolve dedicated daemon")?
            .parent()
            != Some(releases.as_path())
        {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "daemon selection escapes releases",
            ));
        }
        let executable = env.path("/root").join(&candidate.relative_executable);
        let source = tool.adapter().layout.release(&executable)?;
        let after = releases.join(source.file_name().expect("validated release"));
        let home =
            tempfile::tempdir_in(env.path("/root")).context("cannot isolate daemon probe")?;
        let probe = process::run_path(
            env,
            &executable,
            &[
                "app-server".into(),
                "daemon".into(),
                "pid-update-loop".into(),
                "--check-package-ownership".into(),
            ],
            deadline.min(Instant::now() + std::time::Duration::from_secs(10)),
            None,
            Some(home.path()),
        )?;
        if !probe.success {
            return Err(ManagerError::Rejected(
                "invalid_package",
                "release lacks daemon package ownership support",
            ));
        }
        let created = !tools::entry_exists(&after)?;
        if created {
            let stage = tempfile::tempdir_in(&releases).context("cannot stage dedicated daemon")?;
            tools::transfer(env, source, stage.path(), &[], deadline)?;
            upstream::verify_existing(source, stage.path())?;
            rustix::fs::renameat_with(
                rustix::fs::CWD,
                stage.path(),
                rustix::fs::CWD,
                &after,
                rustix::fs::RenameFlags::NOREPLACE,
            )
            .map_err(std::io::Error::from)
            .context("cannot publish daemon release")?;
        } else {
            upstream::verify_existing(source, &after)?;
        }
        Ok(Some(Self {
            created,
            selector,
            before,
            after,
            _lock: lock,
        }))
    }

    pub(super) fn select(&self, rollback: bool) -> Result<()> {
        let (expected, desired) = if rollback {
            (&self.after, &self.before)
        } else {
            (&self.before, &self.after)
        };
        let actual = self
            .selector
            .read_link()
            .context("cannot check daemon selector")?;
        if actual == *desired {
            return Ok(());
        }
        if actual != *expected {
            return Err(ManagerError::Rejected(
                "selection_changed",
                "dedicated daemon selection changed",
            ));
        }
        tools::replace_link(desired, &self.selector)
    }
}
