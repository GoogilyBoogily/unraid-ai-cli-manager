use super::*;
use crate::operations::upstream::Download;
use std::os::unix::fs::PermissionsExt;

pub(super) const VERSION: &str = "0.38.6";
const ARCHIVE: &str = "b3b9b918166ea2b5eb6e4565bf0cf1b6d00499be3cf9d020a924c981d38d734c";
const BINARY: &str = "407e8c1d098c2672320b70eedeebb30f8d97c9be89b12faa0fef729be416d101";

pub(super) fn ensure(
    env: &Environment,
    store: &StorageLease,
    online: bool,
    deadline: Instant,
) -> Result<PathBuf> {
    let dl = Download { env, deadline };
    let name = format!("skillshare-{VERSION}");
    let base = env.path("/root/.ai-cli-manager/skillshare");
    environment::private_directory(&env.path("/root/.ai-cli-manager"))?;
    environment::private_directory(&base)?;
    let binary = base.join(&name);
    let cache = store.root().join(name);
    if !online && tools::entry_exists(&binary)? {
        verify(&dl, &binary)?;
        return Ok(binary);
    }
    let stage = tempfile::tempdir_in(&base).context("cannot stage Skillshare")?;
    let candidate = stage.path().join("skillshare");
    if online {
        let archive = stage.path().join("archive");
        dl.checked(&format!("https://github.com/runkids/skillshare/releases/download/v{VERSION}/skillshare_{VERSION}_linux_amd64.tar.gz"),&archive,ARCHIVE,32<<20)?;
        env.program("gzip")?;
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
                "skillshare".into(),
            ],
            deadline,
        )?;
    } else {
        verify(&dl, &cache)?;
        fs::copy(&cache, &candidate).context("cannot restore cached Skillshare")?;
    }
    verify(&dl, &candidate)?;
    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))
        .context("cannot protect Skillshare")?;
    if online {
        environment::replace_bytes(
            &cache,
            &fs::read(&candidate).context("cannot read Skillshare")?,
        )?;
    }
    fs::rename(candidate, &binary).context("cannot activate Skillshare")?;
    Ok(binary)
}
fn verify(dl: &Download, path: &Path) -> Result<()> {
    let m = path
        .symlink_metadata()
        .context("install Skillshare from Settings")?;
    if !m.is_file() || m.len() > 64 << 20 {
        return Err(INVALID);
    }
    dl.check_digest(path, BINARY)
}
