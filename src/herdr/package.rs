use super::*;
use crate::operations::upstream::Download;
const SHA: &str = "10efdba04b80f46be9c13a68fc28f9293084456f778f60c49f1ed0e4e6eedbee";
const ARCHIVE_SHA: &str = "c2779a183d8dae5183e08a3492b7fcb24e95d5da26386428365a884a9c02066d";
pub(super) const CACHE: &str = "herdr-core-0.1.23";
const INVALID: ManagerError = ManagerError::Rejected(
    "herdr_package",
    "Core cache missing or invalid. Run Install from Settings",
);

// Unraid mounts /run noexec. Keep the verified binary on executable RAM
// alongside the other manager-owned packages, separate from the socket.
pub(super) fn executable(env: &Environment) -> PathBuf {
    env.path("/root/.ai-cli-manager/herdr/hc")
}

fn prepare_directory(env: &Environment) -> Result<PathBuf> {
    let mut path = env.path("/root");
    let root = path
        .symlink_metadata()
        .context("cannot inspect root home")?;
    if !root.is_dir()
        || root.uid() != rustix::process::geteuid().as_raw()
        || root.mode() & 0o022 != 0
    {
        return Err(CONFLICT);
    }
    for name in [".ai-cli-manager", "herdr"] {
        path.push(name);
        if tools::entry_exists(&path)? {
            let meta = path
                .symlink_metadata()
                .context("cannot inspect Core package directory")?;
            if !meta.is_dir() || meta.uid() != rustix::process::geteuid().as_raw() {
                return Err(CONFLICT);
            }
        }
        private_directory(&path)?;
    }
    if rustix::fs::statvfs(&path)
        .map_err(io::Error::from)
        .context("cannot inspect Core executable filesystem")?
        .f_flag
        .contains(rustix::fs::StatVfsMountFlags::NOEXEC)
    {
        return Err(ManagerError::Rejected(
            "herdr_noexec",
            "Core needs executable RAM under /root/.ai-cli-manager",
        ));
    }
    Ok(path)
}

pub(super) fn install(env: &Environment, lease: &StorageLease, online: bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(25);
    let dl = Download { env, deadline };
    let cache = lease.root().join(CACHE);
    let base = prepare_directory(env)?;
    let binary = executable(env);
    let stage = tempfile::tempdir_in(base).context("cannot stage Core")?;
    let candidate = stage.path().join("herdr-core");
    if !online && tools::entry_exists(&binary)? {
        if !binary
            .symlink_metadata()
            .context("cannot inspect Core executable")?
            .is_file()
        {
            return Err(INVALID);
        }
        return dl.check_digest(&binary, SHA);
    }
    let memory = fs::read_to_string(env.path("/proc/meminfo")).context("cannot inspect RAM")?;
    let kib = |key: &str| {
        memory
            .lines()
            .find_map(|s| s.strip_prefix(key))
            .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
            .ok_or(INVALID)
    };
    if kib("MemAvailable:")? < kib("MemTotal:")?.saturating_div(20).max(1024 * 1024) + 65536 {
        return Err(ManagerError::Rejected(
            "insufficient_memory",
            "Core needs 64 MiB beyond the RAM reserve",
        ));
    }
    if online {
        env.program("gzip")?;
        if lease.available_bytes()? < (5 << 30) + (32 << 20) {
            return Err(ManagerError::Rejected(
                "insufficient_capacity",
                "Core installation would consume the storage reserve",
            ));
        }
        let archive = stage.path().join("release.tgz");
        dl.checked(
            &format!("https://releases.herdr.dev/core/{VERSION}/herdr-core-linux-x86_64.tar.gz"),
            &archive,
            ARCHIVE_SHA,
            8 << 20,
        )?;
        process::run_checked(
            env,
            "tar",
            &[
                "--no-same-owner".into(),
                "--no-same-permissions".into(),
                "-xzf".into(),
                archive.into_os_string(),
                "-C".into(),
                stage.path().as_os_str().into(),
                "herdr-core".into(),
            ],
            deadline,
        )?;
    } else {
        if !tools::entry_exists(&cache)? {
            return Err(INVALID);
        }
        let meta = cache
            .symlink_metadata()
            .context("cannot inspect cached Core")?;
        if !meta.is_file() || meta.len() > 16 << 20 {
            return Err(INVALID);
        }
        fs::copy(&cache, &candidate).context("cannot load cached Core")?;
    }
    if !candidate
        .symlink_metadata()
        .context("missing Core executable")?
        .is_file()
    {
        return Err(INVALID);
    }
    dl.check_digest(&candidate, SHA)?;
    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))
        .context("cannot protect Core")?;
    if online {
        environment::replace_bytes(
            &cache,
            &fs::read(&candidate).context("cannot read Core executable")?,
        )?;
    }
    fs::rename(candidate, binary).context("cannot activate Core")
}
