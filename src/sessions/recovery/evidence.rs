use super::*;
use std::io::BufRead;

pub(super) fn title(v: &str) -> bool {
    !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control)
}
pub(super) fn label(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 100
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}
pub(super) fn address(v: &str) -> bool {
    v.strip_prefix('t')
        .is_some_and(|n| !n.is_empty() && n.len() < 18 && n.bytes().all(|b| b.is_ascii_digit()))
}
impl Preferences {
    pub(super) fn valid(&self, tool: Tool) -> bool {
        self.model
            .as_deref()
            .is_none_or(|s| label(s) && s.as_bytes()[0].is_ascii_alphanumeric())
            && self.effort.as_deref().is_none_or(|s| {
                matches!(s, "low" | "medium" | "high")
                    || matches!((tool, s), (Tool::Claude, "max") | (Tool::Codex, "xhigh"))
            })
    }
    fn parse(tool: Tool, id: &str, args: &[&str]) -> Option<Self> {
        let mut prefs = Self::default();
        let mut remaining = args;
        while let [key, value, rest @ ..] = remaining {
            match (tool, *key) {
                (Tool::Claude, "--resume" | "-r") | (Tool::Codex, "resume") if *value == id => {}
                (_, "--model" | "-m") => prefs.model = Some(value.to_string()),
                (Tool::Claude, "--effort") => prefs.effort = Some(value.to_string()),
                (Tool::Codex, "-c" | "--config") => {
                    prefs.effort = Some(
                        value
                            .strip_prefix("model_reasoning_effort=")?
                            .trim_matches('"')
                            .to_string(),
                    )
                }
                _ => return None,
            }
            remaining = rest;
        }
        (remaining.is_empty() && prefs.valid(tool)).then_some(prefs)
    }
}

pub(super) fn interactive(
    tool: Tool,
    owner: &ProcessIdentity,
    id: &str,
) -> Result<Option<Preferences>> {
    let proc = PathBuf::from(format!("/proc/{}", owner.identifier));
    let terminal = proc
        .join("fd/0")
        .read_link()
        .context("cannot inspect agent terminal")?;
    if !terminal.starts_with("/dev/pts")
        && !terminal.starts_with("/dev/tty")
        && !terminal.to_string_lossy().starts_with("/dev/tty")
    {
        return Ok(None);
    }
    let bytes = fs::read(proc.join("cmdline")).context("cannot classify agent")?;
    let args = std::str::from_utf8(&bytes)
        .map_err(|_| INVALID_RECORD)?
        .split_terminator('\0')
        .skip(1)
        .collect::<Vec<_>>();
    if !process::alive(owner)? {
        return Err(INVALID_RECORD);
    }
    Ok(Preferences::parse(tool, id, &args))
}

pub(super) fn project(env: &Environment, cwd: &str) -> Result<Option<(u64, String)>> {
    let path = Path::new(cwd);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(INVALID_RECORD);
    }
    let target = env.path(path);
    let canonical = match target.canonicalize() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result.context("cannot resolve project")?,
    };
    if canonical != target || !canonical.is_dir() {
        return Err(INVALID_RECORD);
    }
    let mut mount = "/".to_string();
    if env.fixture {
        if path.starts_with("/mnt/user") && !crate::storage::available(env, "/mnt/user/appdata")? {
            return Ok(None);
        }
    } else {
        let mounts =
            fs::read_to_string("/proc/self/mountinfo").context("cannot verify project mount")?;
        for line in mounts.lines() {
            if let Some(dir) = line.split_whitespace().nth(4) {
                let dir = dir.replace("\\040", " ").replace("\\134", "\\");
                if dir.len() > mount.len() && path.starts_with(&dir) {
                    mount = dir
                }
            }
        }
        if path.starts_with("/mnt") && mount == "/" {
            return Ok(None);
        }
    }
    Ok(Some((
        canonical.metadata().context("cannot verify project")?.ino(),
        mount,
    )))
}

fn safe_file(file: &Path, tool: Tool) -> Result<bool> {
    if !tools::entry_exists(file)? {
        return Ok(true);
    }
    let meta = file
        .symlink_metadata()
        .context("cannot inspect permission policy")?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(INVALID_RECORD);
    }
    let bytes = fs::read(file).context("cannot read permission policy")?;
    match tool {
        Tool::Claude => {
            let config: Value = serde_json::from_slice(&bytes)?;
            let restricted = config["permissions"].get("allow").is_none_or(|rules| {
                rules.as_array().is_some_and(|rules| {
                    rules.iter().all(|rule| {
                        rule.as_str().is_some_and(|v| {
                            !matches!(
                                v.trim(),
                                "*" | "Bash"
                                    | "Bash(*)"
                                    | "Bash(:*)"
                                    | "PowerShell"
                                    | "PowerShell(*)"
                            )
                        })
                    })
                })
            });
            Ok(config.is_object()
                && restricted
                && config["permissions"].get("defaultMode").is_none_or(|mode| {
                    matches!(mode.as_str(), Some("default" | "plan" | "acceptEdits"))
                }))
        }
        Tool::Codex => {
            let config = std::str::from_utf8(&bytes)
                .map_err(|_| INVALID_RECORD)?
                .parse::<toml_edit::DocumentMut>()?;
            Ok(!config.contains_key("profile")
                && !config.contains_key("default_permissions")
                && config
                    .get("sandbox_mode")
                    .is_none_or(|v| matches!(v.as_str(), Some("workspace-write" | "read-only")))
                && config
                    .get("approval_policy")
                    .is_none_or(|v| matches!(v.as_str(), Some("on-request" | "untrusted"))))
        }
    }
}

fn safe_policy(root: &Path, tool: Tool) -> Result<bool> {
    match tool {
        Tool::Claude => Ok(safe_file(&root.join("settings.json"), tool)?
            && safe_file(&root.join("settings.local.json"), tool)?),
        Tool::Codex => safe_file(&root.join("config.toml"), tool),
    }
}

fn safe_layers(env: &Environment, tool: Tool, cwd: &str) -> Result<bool> {
    let state = tool.persistence().state;
    for dir in Path::new(cwd).ancestors() {
        if !safe_policy(&env.path(dir).join(state), tool)? {
            return Ok(false);
        }
    }
    match tool {
        Tool::Codex => safe_policy(&env.path("/etc/codex"), tool),
        Tool::Claude => {
            let root = env.path("/etc/claude-code");
            if !safe_file(&root.join("managed-settings.json"), tool)? {
                return Ok(false);
            }
            let fragments = root.join("managed-settings.d");
            if tools::entry_exists(&fragments)? {
                for file in fs::read_dir(fragments).context("cannot inspect managed settings")? {
                    let path = file.context("cannot inspect managed settings")?.path();
                    if path.extension().is_some_and(|ext| ext == "json") && !safe_file(&path, tool)?
                    {
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        }
    }
}

fn transcript(root: &Path, tool: Tool, id: &str, cwd: &str) -> Result<bool> {
    let folder = root.join(match tool {
        Tool::Claude => "projects",
        Tool::Codex => "sessions",
    });
    if !tools::entry_exists(&folder)? {
        return Ok(false);
    }
    if !folder
        .symlink_metadata()
        .context("cannot inspect transcripts")?
        .is_dir()
    {
        return Err(INVALID_RECORD);
    }
    let suffix = match tool {
        Tool::Claude => format!("{id}.jsonl"),
        Tool::Codex => format!("-{id}.jsonl"),
    };
    let mut found = false;
    for path in tools::walk(&folder)? {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !(name == suffix
            || tool == Tool::Codex && name.starts_with("rollout-") && name.ends_with(&suffix))
        {
            continue;
        }
        if found
            || !path
                .symlink_metadata()
                .context("cannot inspect transcript")?
                .is_file()
        {
            return Err(INVALID_RECORD);
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(path)
            .context("cannot verify transcript")?;
        let input = io::BufReader::new(file.take(4 << 20));
        for line in input.split(b'\n') {
            let line = line.context("cannot read transcript header")?;
            let row: Value = serde_json::from_slice(&line).map_err(|_| INVALID_RECORD)?;
            let (actual, dir) = match tool {
                Tool::Claude if row.get("sessionId").is_some() && row.get("cwd").is_some() => {
                    (&row["sessionId"], &row["cwd"])
                }
                Tool::Codex if row["type"] == "session_meta" => {
                    (&row["payload"]["id"], &row["payload"]["cwd"])
                }
                _ => continue,
            };
            if actual != id || dir != cwd {
                return Err(INVALID_RECORD);
            }
            found = true;
            break;
        }
    }
    Ok(found)
}

pub(super) fn verified(
    env: &Environment,
    lease: &StorageLease,
    tool: Tool,
    id: &str,
    e: &Entry,
) -> Result<bool> {
    let live = env.path("/root").join(tool.persistence().state);
    let saved = crate::generations::recovery_root(env, lease, tool)?;
    if !safe_policy(&live, tool)? || !safe_layers(env, tool, &e.cwd)? {
        return Err(INVALID_RECORD);
    }
    let index = read_index(saved.join(FILE), tool, 0, timestamp()?)?;
    let matches = |s: &Session| s.session_id == id && s.cwd == e.original && s.state == State::Open;
    if index.tool != tool
        || index.version != 1
        || !index.sessions.iter().any(matches)
        || !read(env, tool, 0, timestamp()?)?
            .sessions
            .iter()
            .any(matches)
    {
        return Err(INVALID_RECORD);
    }
    Ok(transcript(&saved, tool, id, &e.original)? && transcript(&live, tool, id, &e.original)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_noninteractive_and_elevated_launches() {
        for args in [
            vec!["exec", "secret"],
            vec!["login"],
            vec!["--dangerously-skip-permissions"],
            vec!["-p", "secret"],
            vec!["resume", "wrong"],
            vec!["--model", "--flag"],
        ] {
            for tool in Tool::ALL {
                assert!(Preferences::parse(tool, "abc", &args).is_none())
            }
        }
        assert_eq!(
            Preferences::parse(
                Tool::Codex,
                "abc",
                &["resume", "abc", "-c", "model_reasoning_effort=high"]
            )
            .unwrap()
            .effort
            .as_deref(),
            Some("high")
        );
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("config.toml"),
            "sandbox_mode='danger-full-access'",
        )
        .unwrap();
        assert!(!safe_policy(root.path(), Tool::Codex).unwrap());
    }
    #[test]
    fn partial_transcripts_cannot_supply_exact_identity() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (tool, file, header) in [
            (
                Tool::Claude,
                "projects/test/id.jsonl",
                json!({"sessionId":"id","cwd":"/project"}),
            ),
            (
                Tool::Codex,
                "sessions/2026/rollout-test-id.jsonl",
                json!({"type":"session_meta","payload":{"id":"id","cwd":"/project"}}),
            ),
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            assert!(!transcript(root, tool, "id", "/project").unwrap());
            fs::write(&path, "{").unwrap();
            assert!(transcript(root, tool, "id", "/project").is_err());
            fs::write(&path, header.to_string()).unwrap();
            assert!(transcript(root, tool, "id", "/other").is_err());
            assert!(transcript(root, tool, "id", "/project").unwrap());
        }
    }
    #[cfg(all(test, feature = "test-support"))]
    #[test]
    fn elevated_project_and_managed_modes_block_automatic_launch() {
        let root = tempfile::tempdir_in("/tmp").unwrap();
        fs::write(
            root.path().join(".ai-cli-manager-fixture"),
            "ai-cli-manager-fixture-v1\n",
        )
        .unwrap();
        let env = Environment::fixture(root.path()).unwrap();
        for (path, tool, contents) in [
            (
                "/work/.claude/settings.local.json",
                Tool::Claude,
                r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
            ),
            (
                "/work/.codex/config.toml",
                Tool::Codex,
                "approval_policy='never'",
            ),
            (
                "/etc/claude-code/managed-settings.d/policy.json",
                Tool::Claude,
                r#"{"permissions":{"defaultMode":"auto"}}"#,
            ),
            ("/etc/codex/config.toml", Tool::Codex, "profile='untrusted'"),
        ] {
            let file = env.path(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, contents).unwrap();
            assert!(!safe_layers(&env, tool, "/work/sub").unwrap());
            fs::remove_file(file).unwrap();
            assert!(safe_layers(&env, tool, "/work/sub").unwrap());
        }
    }
}
