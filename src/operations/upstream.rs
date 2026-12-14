use super::*;
use crate::tools::AgentPersistence;
use pgp::{
    composed::{Deserializable, DetachedSignature, SignedPublicKey},
    crypto::hash::HashAlgorithm,
    packet::SignatureType,
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
};

const CLAUDE: &str = "https://downloads.claude.ai/claude-code-releases";
const CODEX: &str = "https://releases.openai.com/codex";
const ARCHIVE: &str = "codex-package-x86_64-unknown-linux-musl.tar.gz";
const SUMS: &str = "codex-package_SHA256SUMS";
const INVALID: ManagerError =
    ManagerError::Rejected("invalid_release", "unexpected upstream release metadata");
const INTEGRITY: ManagerError = ManagerError::Rejected(
    "integrity_failed",
    "vendor signature, size or checksum mismatch",
);
const LIMIT: u64 = 768 * 1024 * 1024;

#[derive(Deserialize)]
struct ClaudeManifest {
    version: String,
    platforms: std::collections::HashMap<String, Platform>,
}
#[derive(Deserialize)]
struct Platform {
    binary: String,
    checksum: String,
    size: u64,
}
#[derive(Deserialize)]
struct CodexRelease {
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: String,
}

fn digest(value: &str) -> Result<&str> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(INVALID);
    }
    Ok(value)
}

impl CodexRelease {
    fn checksum(&self, name: &str) -> Result<&str> {
        let mut matches = self.assets.iter().filter(|a| a.name == name);
        let asset = matches.next().ok_or(INVALID)?;
        if matches.next().is_some() {
            return Err(INVALID);
        }
        digest(asset.digest.strip_prefix("sha256:").ok_or(INVALID)?)
    }
}

fn verify_signature(manifest: &[u8], signature: &[u8], key: &str) -> Result<()> {
    let (key, _) = SignedPublicKey::from_string(key).map_err(|_| INTEGRITY)?;
    let (sig, _) =
        DetachedSignature::from_string(std::str::from_utf8(signature).map_err(|_| INTEGRITY)?)
            .map_err(|_| INTEGRITY)?;
    if sig.signature.typ() != Some(SignatureType::Binary)
        || !matches!(
            sig.signature.hash_alg(),
            Some(HashAlgorithm::Sha256 | HashAlgorithm::Sha384 | HashAlgorithm::Sha512)
        )
    {
        return Err(INTEGRITY);
    }
    sig.verify(&key.primary_key, manifest)
        .map_err(|_| INTEGRITY)
}

pub(crate) struct Download<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) deadline: Instant,
}

impl Download<'_> {
    fn fetch(&self, url: &str, path: &Path, limit: u64) -> Result<()> {
        let args: Vec<OsString> = [
            "--disable",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "5",
            "--location",
            "--fail",
            "--silent",
            "--connect-timeout",
            "10",
            "--max-time",
            "180",
            "--max-filesize",
            &limit.to_string(),
            "--output",
        ]
        .into_iter()
        .map(OsString::from)
        .chain([path.as_os_str().to_owned(), url.into()])
        .collect();
        let result = process::run_path(
            self.env,
            &self.env.program("curl")?,
            &args,
            self.deadline,
            Some(&self.env.path("/run/ai-cli-manager/stopping")),
            None,
        )?;
        if !result.success {
            return Err(ManagerError::Rejected(
                "command_failed",
                "vendor download failed",
            ));
        }
        let meta = path.symlink_metadata().context("vendor download missing")?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > limit {
            return Err(INTEGRITY);
        }
        Ok(())
    }
    fn metadata(&self, url: &str) -> Result<Vec<u8>> {
        let file = tempfile::NamedTempFile::new_in(self.env.path("/root"))
            .context("cannot stage metadata")?;
        self.fetch(url, file.path(), 1024 * 1024)?;
        fs::read(file.path()).context("cannot read vendor metadata")
    }
    pub(crate) fn checked(&self, url: &str, path: &Path, expected: &str, limit: u64) -> Result<()> {
        self.fetch(url, path, limit)?;
        self.check_digest(path, expected)
    }
    pub(crate) fn check_digest(&self, path: &Path, expected: &str) -> Result<()> {
        let output = process::run_checked(
            self.env,
            "sha256sum",
            &[path.as_os_str().to_owned()],
            self.deadline,
        )?;
        if output.split(u8::is_ascii_whitespace).next() != Some(digest(expected)?.as_bytes()) {
            return Err(INTEGRITY);
        }
        Ok(())
    }
    fn claude(&self, version: &str, home: &Path) -> Result<PathBuf> {
        let base = format!("{CLAUDE}/{version}");
        let raw = self.metadata(&format!("{base}/manifest.json"))?;
        let signature = self.metadata(&format!("{base}/manifest.json.sig"))?;
        let key = include_str!("../../packaging/claude-code.asc");
        #[cfg(feature = "test-support")]
        let fixture_key = if self.env.fixture {
            configuration::read_optional(&self.env.path("/fixture-signing-key.asc"))?
        } else {
            None
        };
        #[cfg(feature = "test-support")]
        let key = match fixture_key.as_deref() {
            Some(bytes) => std::str::from_utf8(bytes).map_err(|_| INTEGRITY)?,
            None => key,
        };
        verify_signature(&raw, &signature, key)?;
        let manifest: ClaudeManifest = serde_json::from_slice(&raw)?;
        let platform = manifest.platforms.get("linux-x64").ok_or(INVALID)?;
        if manifest.version != version
            || platform.binary != "claude"
            || !(1..=LIMIT).contains(&platform.size)
        {
            return Err(INVALID);
        }
        let path = home.join(Tool::Claude.adapter().releases).join(version);
        private_directory(path.parent().ok_or(INVALID)?)?;
        self.checked(
            &format!("{base}/linux-x64/claude"),
            &path,
            &platform.checksum,
            platform.size,
        )?;
        if path
            .metadata()
            .context("cannot inspect Claude executable")?
            .len()
            != platform.size
        {
            return Err(INTEGRITY);
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
            .context("cannot protect Claude executable")?;
        Ok(path)
    }
    fn codex(&self, version: &str, home: &Path) -> Result<PathBuf> {
        self.env.program("gzip")?;
        self.env.program("tar")?;

        let base = format!("{CODEX}/releases/{version}");
        let release: CodexRelease =
            serde_json::from_slice(&self.metadata(&format!("{base}/release.json"))?)?;
        if release.tag_name != format!("rust-v{version}") {
            return Err(INVALID);
        }
        let sums = home.join(SUMS);
        self.checked(
            &format!("{base}/{SUMS}"),
            &sums,
            release.checksum(SUMS)?,
            1024 * 1024,
        )?;
        let expected = release.checksum(ARCHIVE)?;
        let text = fs::read_to_string(sums).context("cannot read Codex checksums")?;
        let mut lines = text
            .lines()
            .filter(|line| line.split_ascii_whitespace().nth(1) == Some(ARCHIVE));
        if lines.next() != Some(format!("{expected}  {ARCHIVE}").as_str()) || lines.next().is_some()
        {
            return Err(INTEGRITY);
        }
        let archive = home.join(ARCHIVE);
        self.checked(&format!("{base}/{ARCHIVE}"), &archive, expected, LIMIT)?;
        let signature = format!("{ARCHIVE}.sigstore");
        let bundle = home.join(&signature);
        self.checked(
            &format!("{base}/{signature}"),
            &bundle,
            release.checksum(&signature)?,
            1024 * 1024,
        )?;
        self.verify_codex(version, home, &bundle, &archive)?;
        let destination = home
            .join(Tool::Codex.adapter().releases)
            .join(format!("{version}-x86_64-unknown-linux-musl"));
        self.extract(&archive, &destination)?;
        Ok(destination.join("bin/codex"))
    }
    fn extract(&self, archive: &Path, destination: &Path) -> Result<()> {
        private_directory(destination)?;
        let listing = process::run_checked(
            self.env,
            "tar",
            &[
                "--list".into(),
                "--verbose".into(),
                "--numeric-owner".into(),
                "--quoting-style=escape".into(),
                "-zf".into(),
                archive.as_os_str().into(),
            ],
            self.deadline,
        )?;
        check_listing(&listing)?;
        process::run_checked(
            self.env,
            "tar",
            &[
                "--no-same-owner".into(),
                "--no-same-permissions".into(),
                "--keep-old-files".into(),
                "-xzf".into(),
                archive.as_os_str().into(),
                "-C".into(),
                destination.as_os_str().into(),
            ],
            self.deadline,
        )?;
        Ok(())
    }
    fn github_release(&self, tool: Tool, tag: &str) -> Result<CodexRelease> {
        #[derive(Deserialize)]
        struct Release {
            draft: bool,
            prerelease: bool,
            #[serde(flatten)]
            metadata: CodexRelease,
        }
        let repo = repository(tool)?;
        let release: Release = serde_json::from_slice(&self.metadata(&format!(
            "https://api.github.com/repos/{repo}/releases/{tag}"
        ))?)?;
        if release.draft || release.prerelease {
            return Err(INVALID);
        }
        Ok(release.metadata)
    }
    fn github(&self, tool: Tool, version: &str, home: &Path) -> Result<PathBuf> {
        let repo = repository(tool)?;
        let tag = format!("v{version}");
        let release = self.github_release(tool, &format!("tags/{tag}"))?;
        if release.tag_name != tag {
            return Err(INVALID);
        }
        let name = tool.name();
        let asset = format!("{name}-linux-x64.tar.gz");
        let checksum = release.checksum(&asset)?;
        let expected = pinned_digest(tool, version).unwrap_or(checksum);
        if checksum != expected {
            return Err(INTEGRITY);
        }
        let archive = home.join(asset.as_str());
        self.checked(
            &format!("https://github.com/{repo}/releases/download/{tag}/{asset}"),
            &archive,
            expected,
            LIMIT,
        )?;
        let destination = home.join(tool.adapter().releases).join(version);
        let extracted = home.join("extracted");
        self.extract(&archive, &extracted)?;
        let mut entries = fs::read_dir(&extracted).context("cannot inspect archive root")?;
        let entry = entries
            .next()
            .ok_or(INVALID)?
            .context("cannot inspect agent directory")?;
        if entries.next().is_some()
            || entry.file_name() != name
            || entry.path().is_dir() != (tool == Tool::Pi)
        {
            return Err(INVALID);
        }
        private_directory(&home.join(tool.adapter().releases))?;
        let source = if tool == Tool::Pi {
            extracted.join("pi")
        } else {
            extracted
        };
        fs::rename(source, &destination).context("cannot stage agent release")?;
        Ok(destination.join(name))
    }
}
pub(super) fn pinned_digest(tool: Tool, version: &str) -> Option<&'static str> {
    Some(match (tool, version) {
        (Tool::Pi, "1.10.0") => "9d3ab63c88f9974b74526b206592f50b2ef6e5858a5016d174a0234b28a6bd82",
        (Tool::Opencode, "2.5.1") => {
            "44fb9fb3de611c98ea42a1f5b5fc016952044f69afafd392b86f867b64291def"
        }
        _ => return None,
    })
}

fn repository(tool: Tool) -> Result<&'static str> {
    match tool {
        Tool::Pi => Ok("earendil-works/pi"),
        Tool::Opencode => Ok("anomalyco/opencode"),
        _ => Err(INVALID),
    }
}

fn check_listing(bytes: &[u8]) -> Result<()> {
    let mut names = std::collections::HashSet::new();
    let mut total = 0u64;
    if bytes.is_empty() || bytes.len() >= 1_048_576 {
        return Err(INVALID);
    }
    for line in std::str::from_utf8(bytes).map_err(|_| INVALID)?.lines() {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let [mode, _, size, _, _, name] = fields.as_slice() else {
            return Err(INVALID);
        };
        total = total
            .checked_add(size.parse().map_err(|_| INVALID)?)
            .ok_or(INVALID)?;
        if !mode.starts_with(['d', '-'])
            || mode.contains(['s', 'S', 't', 'T'])
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-/+".contains(&b))
            || !Path::new(name)
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
            || !names.insert(name.trim_end_matches('/'))
            || names.len() > 4096
            || total > LIMIT
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

pub(super) fn resolve(
    env: &Environment,
    tool: Tool,
    policy: &ReleasePolicy,
    deadline: Instant,
) -> Result<String> {
    let download = Download { env, deadline };
    let version = match policy {
        ReleasePolicy::Pinned(version) => version.clone(),
        ReleasePolicy::VerifiedOnly => {
            return Err(ManagerError::Rejected(
                "review_required",
                "select an upstream channel before updating",
            ));
        }
        _ => match tool {
            Tool::Opencode | Tool::Pi => download
                .github_release(tool, "latest")?
                .tag_name
                .strip_prefix('v')
                .ok_or(INVALID)?
                .to_owned(),
            Tool::Claude => {
                let channel = if *policy == ReleasePolicy::LatestStable {
                    "stable"
                } else {
                    "latest"
                };
                let raw = download.metadata(&format!("{CLAUDE}/{channel}"))?;
                std::str::from_utf8(&raw)
                    .map_err(|_| INVALID)?
                    .trim()
                    .to_owned()
            }
            Tool::Codex => {
                let release: CodexRelease = serde_json::from_slice(
                    &download.metadata(&format!("{CODEX}/channels/latest"))?,
                )?;
                release
                    .tag_name
                    .strip_prefix("rust-v")
                    .ok_or(INVALID)?
                    .to_owned()
            }
        },
    };
    version_numbers(&version).ok_or(INVALID)?;
    Ok(version)
}

pub(super) fn stage(
    env: &Environment,
    tool: Tool,
    version: &str,
    home: &Path,
    deadline: Instant,
) -> Result<()> {
    version_numbers(version).ok_or(INVALID)?;
    private_directory(&home.join(tool.persistence().state))?;
    private_directory(&home.join(".local/bin"))?;
    let download = Download { env, deadline };
    let binary = match tool {
        Tool::Claude => download.claude(version, home)?,
        Tool::Codex => download.codex(version, home)?,
        Tool::Pi | Tool::Opencode => download.github(tool, version, home)?,
    };
    symlink(binary, home.join(".local/bin").join(tool.selection_name()))
        .context("cannot stage launcher")
}

pub(super) fn capacity(env: &Environment, tool: Tool) -> Result<()> {
    let settings = env.settings()?;
    let reserve = settings.tool(tool);
    let parent = crate::storage::parent(env, settings.storage_path(tool))?;
    let available = generations::available_bytes(&parent)?;
    let home = env.path("/root");
    let live = if tools::entry_exists(&home.join(tool.persistence().package))? {
        generations::required_bytes(tool, &home, Some(&home))?
    } else {
        0
    };
    let daemon = tool
        .adapter()
        .daemon
        .as_ref()
        .is_some_and(|d| env.path(d.root).join("current").is_symlink());
    if available
        < (u64::from(reserve.storage_reserve_mib) << 20)
            .saturating_add(if daemon { 2 * LIMIT } else { LIMIT })
            .saturating_add(if tool == Tool::Codex { COSIGN_SIZE } else { 0 })
            .saturating_add(live)
    {
        return Err(ManagerError::Rejected(
            "insufficient_capacity",
            "save space and persistent reserve take priority over updates",
        ));
    }
    let staging = if tool == Tool::Codex {
        2 * LIMIT + COSIGN_SIZE
    } else {
        LIMIT
    };
    check_memory(env, reserve, staging)
}

pub(crate) fn check_memory(
    env: &Environment,
    reserve: &crate::domain::ToolSettings,
    staging: u64,
) -> Result<()> {
    let memory =
        fs::read_to_string(env.path("/proc/meminfo")).context("cannot check RAM reserve")?;
    let kib = |field: &str| -> Result<u64> {
        memory
            .lines()
            .find_map(|line| line.strip_prefix(field))
            .and_then(|line| line.trim().strip_suffix(" kB"))
            .and_then(|n| n.parse::<u64>().ok())
            .and_then(|n| n.checked_mul(1024))
            .ok_or(ManagerError::Rejected(
                "invalid_memory",
                "cannot read RAM capacity",
            ))
    };
    let minimum = (u64::from(reserve.ram_reserve_mib) << 20)
        .max(kib("MemTotal:")? / 100 * u64::from(reserve.ram_reserve_percent));
    if kib("MemAvailable:")? < minimum.saturating_add(staging) {
        return Err(ManagerError::Rejected(
            "insufficient_memory",
            "insufficient RAM for staging and reserve",
        ));
    }
    Ok(())
}

const COSIGN_URL: &str =
    "https://github.com/sigstore/cosign/releases/download/v3.1.6/cosign-linux-amd64";
const COSIGN_SHA256: &str = "318a99ade4156a0c4113aa983b46c0a0830fa7896a096c63121ee47b610a94c6";
const COSIGN_SIZE: u64 = 147_143_814;

impl Download<'_> {
    fn verifier(&self, home: &Path) -> Result<PathBuf> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        #[cfg(feature = "test-support")]
        if self.env.fixture && self.env.path("/bin/cosign").is_file() {
            return Ok(self.env.path("/bin/cosign"));
        }
        let lease = generations::StorageLease::acquire(self.env, Tool::Codex, true)?;
        let root = lease.root();
        let cache = root.join("cosign-3.1.6-linux-amd64");
        let binary = home.join("cosign");
        if tools::entry_exists(&cache)? {
            let mut input = fs::OpenOptions::new()
                .read(true)
                .custom_flags(
                    (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
                )
                .open(&cache)
                .context("cannot open cached verifier")?;
            let meta = input.metadata().context("cannot inspect cached verifier")?;
            if !meta.is_file()
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.mode() & 0o077 != 0
                || meta.len() != COSIGN_SIZE
            {
                return Err(INTEGRITY);
            }
            let mut output = fs::File::create_new(&binary).context("cannot stage verifier")?;
            std::io::copy(&mut input, &mut output).context("cannot copy verifier")?;
            drop(output);
            self.check_digest(&binary, COSIGN_SHA256)?;
        } else {
            self.checked(COSIGN_URL, &binary, COSIGN_SHA256, COSIGN_SIZE)?;
            let mut temp = tempfile::NamedTempFile::new_in(root).context("cannot stage cache")?;
            std::io::copy(
                &mut fs::File::open(&binary).context("cannot read verifier")?,
                &mut temp,
            )
            .context("cannot cache verifier")?;
            temp.as_file().sync_all().context("cannot sync verifier")?;
            temp.persist_noclobber(cache)
                .map_err(|e| ManagerError::Io {
                    context: "cannot publish verifier",
                    source: e.error,
                })?;
        }
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700))
            .context("cannot protect verifier")?;
        Ok(binary)
    }
    fn verify_codex(
        &self,
        version: &str,
        home: &Path,
        bundle: &Path,
        archive: &Path,
    ) -> Result<()> {
        let verifier = self.verifier(home)?;
        let identity = format!(
            "https://github.com/openai/codex/.github/workflows/rust-release.yml@refs/tags/rust-v{version}"
        );
        let output = process::run_path(
            self.env,
            &verifier,
            &[
                "verify-blob".into(),
                "--bundle".into(),
                bundle.as_os_str().into(),
                "--certificate-identity".into(),
                identity.into(),
                "--certificate-oidc-issuer".into(),
                "https://token.actions.githubusercontent.com".into(),
                archive.as_os_str().into(),
            ],
            self.deadline,
            None,
            Some(home),
        )?;
        if !output.success {
            return Err(ManagerError::Rejected(
                "signature_unverified",
                "Codex signature or Sigstore trust verification failed",
            ));
        }
        Ok(())
    }
}

pub(super) fn verify_existing(staged: &Path, live: &Path) -> Result<()> {
    use std::io::Read;
    let mut pending = vec![(staged.to_owned(), live.to_owned())];
    let mut a = [0; 32768];
    let mut b = [0; 32768];
    while let Some((left, right)) = pending.pop() {
        let source = left
            .symlink_metadata()
            .context("cannot inspect staged release")?;
        let target = right
            .symlink_metadata()
            .context("cannot inspect existing release")?;
        if source.file_type() != target.file_type() {
            return Err(INTEGRITY);
        }
        if source.is_dir() {
            let entries = |path: &Path| -> Result<std::collections::BTreeSet<OsString>> {
                fs::read_dir(path)
                    .context("cannot enumerate release")?
                    .map(|e| {
                        e.map(|e| e.file_name())
                            .context("cannot inspect release entry")
                    })
                    .collect()
            };
            let names = entries(&left)?;
            if names != entries(&right)? {
                return Err(INTEGRITY);
            }
            pending.extend(
                names
                    .into_iter()
                    .map(|name| (left.join(&name), right.join(&name))),
            );
        } else if source.is_file() && source.len() == target.len() {
            let mut left = fs::File::open(left).context("cannot read staged file")?;
            let mut right = fs::File::open(right).context("cannot read existing file")?;
            loop {
                let n = left.read(&mut a).context("cannot compare staged file")?;
                if n == 0 {
                    break;
                }
                right
                    .read_exact(&mut b[..n])
                    .context("cannot compare existing file")?;
                if a[..n] != b[..n] {
                    return Err(INTEGRITY);
                }
            }
        } else if !source.is_symlink()
            || left.read_link().context("cannot read staged link")?
                != right.read_link().context("cannot read existing link")?
        {
            return Err(INTEGRITY);
        }
    }
    Ok(())
}
