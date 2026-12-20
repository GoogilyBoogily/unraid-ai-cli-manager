use super::*;
use rustix::fs::{Mode, OFlags};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
const MAX_FILE: u64 = 256 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;

pub(super) fn valid_name(s: &str) -> bool {
    s.len() <= 96
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
fn valid_path(s: &str) -> bool {
    let mut parts = s.split('/');
    match parts.next() {
        Some("instructions") => parts.next().is_none(),
        Some("skills") => {
            let rest = parts.collect::<Vec<_>>();
            (2..=8).contains(&rest.len()) && rest.iter().all(|p| valid_name(p))
        }
        _ => false,
    }
}
pub(super) fn validate(files: &Files) -> Result<()> {
    let mut names = BTreeSet::new();
    if files.len() > 256
        || files.values().map(String::len).sum::<usize>() > MAX_TOTAL
        || files.iter().any(|(k, v)| {
            !valid_path(k)
                || !names.insert(k.to_ascii_lowercase())
                || v.len() > MAX_FILE as usize
                || v.contains('\0')
        })
    {
        return Err(INVALID);
    }
    Ok(())
}
pub(super) fn directory(parent: &File, path: &str, create: bool) -> Result<Option<File>> {
    let mut dir = parent.try_clone().context("cannot pin skill directory")?;
    for name in path.split('/') {
        if !valid_name(name) && !matches!(name, ".claude" | ".codex" | ".pi" | ".opencode-managed")
        {
            return Err(INVALID);
        }
        let open = || {
            rustix::fs::openat(
                &dir,
                name,
                OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC,
                Mode::empty(),
            )
        };
        let next = match open() {
            Err(rustix::io::Errno::NOENT) if create => {
                rustix::fs::mkdirat(&dir, name, Mode::RWXU).map_err(|_| INVALID)?;
                open()
            }
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            result => result,
        };
        dir = next.map_err(|_| INVALID)?.into();
    }
    Ok(Some(dir))
}
pub(super) fn read(path: &Path, limit: u64) -> Result<Option<String>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(INVALID),
    };
    trusted(&file)?;
    let meta = file.metadata().context("cannot inspect managed file")?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > limit {
        return Err(INVALID);
    }
    let mut contents = String::new();
    file.take(limit + 1)
        .read_to_string(&mut contents)
        .context("expected UTF-8 skill content")?;
    if contents.len() as u64 > limit || contents.contains('\0') {
        return Err(INVALID);
    }
    Ok(Some(contents))
}
fn collect(
    dir: &File,
    prefix: &str,
    files: &mut Files,
    remaining: &mut usize,
    depth: usize,
) -> Result<()> {
    if depth > 7 {
        return Err(INVALID);
    }
    trusted(dir)?;
    let anchor = storage::anchor(dir);
    for entry in fs::read_dir(&anchor).context("cannot list skills")? {
        *remaining = remaining.checked_sub(1).ok_or(INVALID)?;
        let entry = entry.context("cannot inspect skill")?;
        let name = entry.file_name().into_string().map_err(|_| INVALID)?;
        if !valid_name(&name) {
            return Err(INVALID);
        }
        let key = format!("{prefix}/{name}");
        if entry
            .file_type()
            .context("cannot inspect skill type")?
            .is_dir()
        {
            let child = directory(dir, &name, false)?.ok_or(INVALID)?;
            collect(&child, &key, files, remaining, depth + 1)?;
            if depth == 0 && !files.contains_key(&format!("{key}/SKILL.md")) {
                return Err(INVALID);
            }
        } else {
            if depth == 0 {
                return Err(INVALID);
            }
            files.insert(key, read(&entry.path(), MAX_FILE)?.ok_or(INVALID)?);
            validate(files)?;
        }
    }
    Ok(())
}
fn trusted(file: &File) -> Result<()> {
    let meta = file.metadata().context("cannot inspect skill source")?;
    if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o022 != 0 {
        return Err(UNTRUSTED);
    }
    Ok(())
}
pub(super) fn source(env: &Environment, tool: Tool, trust: &Trust) -> Result<Files> {
    let dir = storage::parent(env, &format!("{}/source-id", trust.path))?;
    let m = dir.metadata().context("cannot verify source")?;
    if m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o022 != 0
        || read(&storage::anchor(&dir).join("source-id"), 96)?
            .as_deref()
            .map(str::trim)
            != Some(&trust.identity)
    {
        return Err(UNTRUSTED);
    }
    let mut remaining = 512;
    let mut files = layer(&dir, tool, &mut remaining)?;
    if let Some(machine) = &trust.machine {
        // Never silently fall back to shared files if the chosen mirror is missing.
        let machines = directory(&dir, "machines", false)?.ok_or(UNTRUSTED)?;
        trusted(&machines)?;
        let host = directory(&machines, machine, false)?.ok_or(UNTRUSTED)?;
        let overrides = layer(&host, tool, &mut remaining)?;
        // A skill is a unit. Don't combine a replacement SKILL.md with
        // stale helpers or references from the shared version.
        files.retain(|key, _| {
            let Some(skill) = key
                .strip_prefix("skills/")
                .and_then(|p| p.split('/').next())
            else {
                return true;
            };
            !overrides.contains_key(&format!("skills/{skill}/SKILL.md"))
        });
        files.extend(overrides);
    }
    validate(&files)?;
    if files.is_empty() {
        return Err(INVALID);
    }
    Ok(files)
}

fn layer(dir: &File, tool: Tool, remaining: &mut usize) -> Result<Files> {
    trusted(dir)?;
    let mut files = Files::new();
    if let Some(skills) = directory(dir, "skills", false)? {
        collect(&skills, "skills", &mut files, remaining, 0)?;
    }
    if matches!(tool, Tool::Claude | Tool::Codex)
        && let Some(extras) = directory(dir, "extras", false)?
        && let Some(extra) = directory(&extras, tool.name(), false)?
    {
        trusted(&extras)?;
        trusted(&extra)?;
        if let Some(text) = read(&storage::anchor(&extra).join("instructions.md"), MAX_FILE)? {
            files.insert("instructions".into(), text);
        }
    }
    validate(&files)?;
    Ok(files)
}
pub(super) fn stage(
    env: &Environment,
    binary: &Path,
    files: &Files,
    deadline: Instant,
) -> Result<()> {
    let stage = tempfile::tempdir_in(env.path("/root")).context("cannot isolate Skillshare")?;
    let home = stage.path();
    let config = home.join(".config/skillshare");
    let output = home.join("output");
    let mut count = 0;
    for (key, value) in files {
        if key == "instructions" {
            continue;
        }
        environment::write_bytes(&config.join(key), value.as_bytes())?;
        if key.ends_with("/SKILL.md") {
            count += 1
        }
    }
    if count == 0 {
        return Ok(());
    }
    environment::write_json(
        &config.join("config.yaml"),
        &json!({"source":config.join("skills"),"targets":{"managed":{"skills":{"path":output,"mode":"copy"}}}}),
    )?;
    let result = process::run_path(
        env,
        binary,
        &["sync".into(), "--global".into(), "--json".into()],
        deadline,
        Some(&env.path("/run/ai-cli-manager/stopping")),
        Some(home),
    )?;
    if !result.success || serde_json::from_slice::<Value>(&result.stdout)?["linked"] != count {
        return Err(INVALID);
    }
    let out = directory(
        &File::open(home).context("cannot open isolated home")?,
        "output",
        false,
    )?
    .ok_or(INVALID)?;
    for (key, value) in files {
        if let Some(relative) = key.strip_prefix("skills/") {
            let (parent, name) = relative.rsplit_once('/').ok_or(INVALID)?;
            let dir = directory(&out, parent, false)?.ok_or(INVALID)?;
            if read(&storage::anchor(&dir).join(name), MAX_FILE)?.as_ref() != Some(value) {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

pub(super) fn target(
    env: &Environment,
    tool: Tool,
    key: &str,
    create: bool,
) -> Result<Option<(File, PathBuf)>> {
    if !valid_path(key) {
        return Err(INVALID);
    }
    let base = match tool {
        Tool::Claude => ".claude",
        Tool::Codex => ".codex",
        Tool::Pi => ".pi/agent",
        Tool::Opencode => ".opencode-managed/config/opencode",
    };
    let relative = match (key, tool) {
        ("instructions", Tool::Claude) => "CLAUDE.md",
        ("instructions", Tool::Codex) => "AGENTS.md",
        ("instructions", _) => return Err(INVALID),
        _ => key,
    };
    let path = format!("{base}/{relative}");
    let (parent, name) = path.rsplit_once('/').ok_or(INVALID)?;
    let root = File::open(env.path("/root")).context("cannot open RAM home")?;
    Ok(directory(&root, parent, create)?.map(|dir| {
        let path = storage::anchor(&dir).join(name);
        (dir, path)
    }))
}
pub(super) fn live(env: &Environment, tool: Tool, key: &str) -> Result<Option<String>> {
    match target(env, tool, key, false)? {
        Some((_dir, path)) => read(&path, MAX_FILE),
        None => Ok(None),
    }
}
