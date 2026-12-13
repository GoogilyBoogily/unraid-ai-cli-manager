use crate::{
    domain::{Context, ManagerError, Result},
    environment::Environment,
};
use std::{
    fs::{self, File},
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

const INVALID: ManagerError = ManagerError::Rejected(
    "invalid_storage",
    "choose a private directory inside a mounted share or pool",
);

pub(crate) fn validate_path(path: &str) -> Result<()> {
    let Some(relative) = path.strip_prefix("/mnt/") else {
        return Err(INVALID);
    };
    if path.len() > 512
        || relative.split('/').count() < 3
        || relative.split('/').any(|part| {
            part.is_empty()
                || part.starts_with('.')
                || part.trim() != part
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-. ".contains(&byte))
        })
    {
        return Err(INVALID);
    }
    let mount = relative.split('/').next().expect("mount name");
    if mount.contains(' ') || matches!(mount, "user0" | "disks" | "remotes" | "rootshare") {
        return Err(INVALID);
    }
    Ok(())
}

pub(crate) fn check_overlap(left: &str, right: &str) -> Result<()> {
    validate_path(left)?;
    validate_path(right)?;
    let relative =
        |path: &str| PathBuf::from(path.splitn(4, '/').nth(3).expect("validated storage path"));
    if relative(left).starts_with(relative(right)) || relative(right).starts_with(relative(left)) {
        return Err(ManagerError::Rejected(
            "storage_overlap",
            "storage locations overlap or may alias through user shares",
        ));
    }
    Ok(())
}

fn mount(path: &str) -> &str {
    path.split('/').nth(2).expect("validated storage path")
}

pub(crate) fn available(environment: &Environment, path: &str) -> Result<bool> {
    validate_path(path)?;
    let name = mount(path);
    if environment.fixture {
        let marker = if name == "user" {
            "/.storage-mounted".to_owned()
        } else {
            format!("/.mounted-{name}")
        };
        return Ok(
            environment.path(marker).is_file() && environment.path(format!("/mnt/{name}")).is_dir()
        );
    }
    Ok(
        std::process::Command::new(environment.program("mountpoint")?)
            .args(["-q", &format!("/mnt/{name}")])
            .status()
            .context("cannot check storage mount")?
            .success(),
    )
}

pub(crate) fn anchor(directory: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        directory.as_raw_fd()
    ))
}

pub(crate) fn verify_mount(environment: &Environment, path: &str, directory: &File) -> Result<()> {
    if environment.fixture {
        return Ok(());
    }
    let information = fs::read_to_string(format!("/proc/self/fdinfo/{}", directory.as_raw_fd()))
        .context("cannot inspect mount handle")?;
    let identifier = information
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:").map(str::trim))
        .ok_or(INVALID)?;
    let mounts =
        fs::read_to_string("/proc/self/mountinfo").context("cannot inspect storage mounts")?;
    if !matches_mount(&mounts, identifier, path) {
        return Err(ManagerError::Rejected(
            "storage_changed",
            "storage mount identity changed",
        ));
    }
    Ok(())
}

fn matches_mount(mounts: &str, identifier: &str, path: &str) -> bool {
    let expected = PathBuf::from("/mnt").join(mount(path));
    let mut mounted = false;
    let mut pinned = false;
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let id = fields.next();
        let Some(point) = fields.nth(3) else { continue };
        let point = PathBuf::from(point.replace(r"\040", " "));
        mounted |= point == expected;
        pinned |= id == Some(identifier)
            && point.starts_with(&expected)
            && Path::new(path).starts_with(point);
    }
    mounted && pinned
}

pub(crate) fn parent(environment: &Environment, path: &str) -> Result<File> {
    if !available(environment, path)? {
        return Err(ManagerError::Rejected(
            "waiting_for_storage",
            "selected storage is not mounted",
        ));
    }
    let mut directory = File::open(environment.path("/")).context("cannot open filesystem root")?;
    for component in Path::new(path).parent().ok_or(INVALID)?.iter().skip(1) {
        directory = rustix::fs::openat(
            &directory,
            component,
            rustix::fs::OFlags::DIRECTORY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .map_err(io::Error::from)
        .context("storage parent must exist without symlinks")?
        .into();
    }
    verify_mount(environment, path, &directory)?;
    Ok(directory)
}

#[cfg(test)]
mod tests {
    use super::matches_mount;

    #[test]
    fn pinned_mount_must_be_on_the_selected_path_inside_a_mounted_pool() {
        let nested = r"42 41 0:2 / /mnt/cache/agent\040state rw - zfs pool/state rw";
        let mounts = format!(
            "41 1 0:1 / /mnt/cache rw - zfs pool rw\n{nested}\n43 1 0:3 / /mnt/cache2 rw - zfs other rw"
        );
        let path = "/mnt/cache/agent state/codex";
        assert!(matches_mount(&mounts, "41", "/mnt/cache/appdata/codex"));
        assert!(matches_mount(&mounts, "42", path));
        assert!(!matches_mount(nested, "42", path));
        assert!(!matches_mount(
            &mounts,
            "42",
            "/mnt/cache/agent states/codex"
        ));
        assert!(!matches_mount(&mounts, "43", path));
        assert!(!matches_mount(&mounts, "44", path));
    }
}
