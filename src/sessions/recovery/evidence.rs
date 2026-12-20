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
pub(in crate::sessions) fn restricted_args(tool: Tool) -> Option<&'static [&'static str]> {
    match tool {
        Tool::Claude => Some(&["--permission-mode", "plan"]),
        Tool::Codex => Some(&["--sandbox", "read-only", "--ask-for-approval", "on-request"]),
        Tool::Pi | Tool::Opencode => None,
    }
}

impl Preferences {
    pub(super) fn append_managed(&self, tool: Tool, args: &mut Vec<String>) -> Result<()> {
        // A shared Codex daemon cannot identify which terminal owns a hook.
        if tool == Tool::Codex {
            args.push("--no-daemon".into());
        }
        self.append(tool, args)
    }

    pub(super) fn append(&self, tool: Tool, args: &mut Vec<String>) -> Result<()> {
        if self.restricted {
            args.extend(
                restricted_args(tool)
                    .ok_or(INVALID_RECORD)?
                    .iter()
                    .copied()
                    .map(String::from),
            );
        }
        if let Some(model) = &self.model {
            args.extend(["--model".into(), model.clone()]);
        }
        if let Some(effort) = &self.effort {
            args.extend(tool.effort_args(effort).ok_or(INVALID_RECORD)?);
        }
        Ok(())
    }
    pub(super) fn valid(&self, tool: Tool) -> bool {
        (!self.restricted || restricted_args(tool).is_some())
            && self
                .model
                .as_deref()
                .is_none_or(|s| label(s) && s.as_bytes()[0].is_ascii_alphanumeric())
            && self.effort.as_deref().is_none_or(|s| {
                tool.effort_args(s).is_some() && matches!(s, "low" | "medium" | "high")
                    || matches!((tool, s), (Tool::Claude, "max") | (Tool::Codex, "xhigh"))
            })
    }
    pub(super) fn parse(tool: Tool, id: &str, args: &[&str]) -> Option<Self> {
        let mut prefs = Self::default();
        let mut resumed = false;
        let mut remaining = if tool == Tool::Opencode {
            args.strip_prefix(&["--standalone"]).unwrap_or(args)
        } else {
            args
        };
        let mut standalone = false;
        while !remaining.is_empty() {
            if tool == Tool::Codex && !standalone && remaining[0] == "--no-daemon" {
                standalone = true;
                remaining = &remaining[1..];
                continue;
            }
            let [key, value, rest @ ..] = remaining else {
                return None;
            };
            if !prefs.restricted
                && let Some(tail) =
                    restricted_args(tool).and_then(|flags| remaining.strip_prefix(flags))
            {
                prefs.restricted = true;
                remaining = tail;
                continue;
            }
            match (tool, *key) {
                (_, flag)
                    if (flag == tool.resume_flag() || tool == Tool::Claude && flag == "-r")
                        && !resumed
                        && *value == id =>
                {
                    resumed = true
                }
                (Tool::Pi, "--session")
                    if !resumed
                        && Path::new(value).is_absolute()
                        && value.ends_with(&format!("_{id}.jsonl")) =>
                {
                    resumed = true
                }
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

pub(super) fn terminal(proc: &Path) -> Result<bool> {
    let terminal = proc
        .join("fd/0")
        .read_link()
        .context("cannot inspect agent terminal")?;
    Ok(terminal.starts_with("/dev/pts") || terminal.to_string_lossy().starts_with("/dev/tty"))
}

pub(super) fn interactive(
    tool: Tool,
    owner: &ProcessIdentity,
    id: &str,
) -> Result<Option<Preferences>> {
    let proc = PathBuf::from(format!("/proc/{}", owner.identifier));
    if !terminal(&proc)? {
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
    check_policy_file(file, tool, false)
}

// Only the two known user defaults overridden by the fixed argv are eligible.
// Allow rules, named profiles, managed and project policies still apply.
fn check_policy_file(file: &Path, tool: Tool, override_default: bool) -> Result<bool> {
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
        Tool::Pi => Ok(false),
        Tool::Opencode => {
            let config: Value = serde_json::from_slice(&bytes)?;
            Ok(config.is_object() && restricted_opencode(&config))
        }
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
                        || (override_default && mode == "auto")
                }))
        }
        Tool::Codex => {
            let config = std::str::from_utf8(&bytes)
                .map_err(|_| INVALID_RECORD)?
                .parse::<toml_edit::DocumentMut>()?;
            Ok(!config.contains_key("profile")
                && !config.contains_key("default_permissions")
                && config.get("sandbox_mode").is_none_or(|v| {
                    matches!(v.as_str(), Some("workspace-write" | "read-only"))
                        || (override_default && v.as_str() == Some("danger-full-access"))
                })
                && config
                    .get("approval_policy")
                    .is_none_or(|v| matches!(v.as_str(), Some("on-request" | "untrusted"))))
        }
    }
}

fn restricted_opencode(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().all(|(key, value)| match key.as_str() {
            "permission" | "permissions" => restricted_grant(value),
            "tools" => false,
            _ => restricted_opencode(value),
        }),
        Value::Array(entries) => entries.iter().all(restricted_opencode),
        _ => true,
    }
}
fn restricted_grant(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.values().all(restricted_grant),
        Value::String(action) => matches!(action.as_str(), "ask" | "deny"),
        _ => false,
    }
}
fn opencode_policy(root: &Path) -> Result<bool> {
    if root.is_symlink() || root.parent().is_some_and(Path::is_symlink) {
        return Ok(false);
    }
    for name in [
        "opencode.json",
        "opencode.jsonc",
        "config.json",
        "cli.json",
        "cli.jsonc",
    ] {
        if !safe_file(&root.join(name), Tool::Opencode)? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn safe_policy(root: &Path, tool: Tool) -> Result<bool> {
    check_policy(root, tool, false)
}
fn check_policy(root: &Path, tool: Tool, override_default: bool) -> Result<bool> {
    match tool {
        Tool::Claude => Ok(
            check_policy_file(&root.join("settings.json"), tool, override_default)?
                && check_policy_file(&root.join("settings.local.json"), tool, override_default)?,
        ),
        Tool::Pi => Ok(true),
        Tool::Opencode => opencode_policy(&root.join("config/opencode")),
        Tool::Codex => check_policy_file(&root.join("config.toml"), tool, override_default),
    }
}

fn safe_layers(env: &Environment, tool: Tool, cwd: &str) -> Result<bool> {
    let state = tool.persistence().state;
    for dir in Path::new(cwd).ancestors() {
        if tool == Tool::Opencode {
            let project = env.path(dir);
            if !safe_file(&project.join("opencode.json"), tool)?
                || !safe_file(&project.join("opencode.jsonc"), tool)?
                || !opencode_policy(&project.join(".opencode"))?
            {
                return Ok(false);
            }
            continue;
        }
        // The home policy was already checked, including for projects below /root.
        if dir != Path::new("/root") && !safe_policy(&env.path(dir).join(state), tool)? {
            return Ok(false);
        }
    }
    match tool {
        Tool::Pi => Ok(true),
        Tool::Opencode => opencode_policy(&env.path("/etc/opencode")),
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
    transcript_at(root, tool, id, cwd, false)
}

fn transcript_at(root: &Path, tool: Tool, id: &str, cwd: &str, saved: bool) -> Result<bool> {
    if tool == Tool::Opencode {
        if !id.starts_with("ses_") {
            return Err(INVALID_RECORD);
        }
        let database = tools::opencode_database(root, saved)?;
        Ok(database.query_row(
            "SELECT EXISTS(SELECT 1 FROM session_v2 WHERE id=?1 AND directory=?2
             AND parent_id IS NULL AND time_archived IS NULL)",
            [id, cwd],
            |row| row.get(0),
        )?)
    } else {
        Ok(transcript_file(root, tool, id, cwd)?.is_some())
    }
}
pub(super) fn transcript_file(
    root: &Path,
    tool: Tool,
    id: &str,
    cwd: &str,
) -> Result<Option<std::path::PathBuf>> {
    let folder = root.join(match tool {
        Tool::Opencode => return Err(INVALID_RECORD),
        Tool::Claude => "projects",
        Tool::Codex | Tool::Pi => "sessions",
    });
    if !tools::entry_exists(&folder)? {
        return Ok(None);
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
        Tool::Pi => format!("_{id}.jsonl"),
        Tool::Opencode => return Err(INVALID_RECORD),
    };
    let mut found = None;
    for path in tools::walk(&folder)? {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !(name == suffix
            || tool == Tool::Pi && name.ends_with(&suffix)
            || tool == Tool::Codex && name.starts_with("rollout-") && name.ends_with(&suffix))
        {
            continue;
        }
        if found.is_some()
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
            .open(&path)
            .context("cannot verify transcript")?;
        let input = io::BufReader::new(file.take(4 << 20));
        for line in input.split(b'\n') {
            let line = line.context("cannot read transcript header")?;
            let row: Value = serde_json::from_slice(&line).map_err(|_| INVALID_RECORD)?;
            let (actual, dir) = match tool {
                Tool::Pi if row["type"] == "session" && row["version"] == 3 => {
                    (&row["id"], &row["cwd"])
                }
                Tool::Pi => return Err(INVALID_RECORD),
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
            found = Some(path);
            break;
        }
    }
    Ok(found)
}

pub(super) fn permitted(
    env: &Environment,
    tool: Tool,
    cwd: &str,
    restricted: bool,
) -> Result<bool> {
    Ok(check_policy(
        &env.path("/root").join(tool.persistence().state),
        tool,
        restricted,
    )? && safe_layers(env, tool, cwd)?)
}
pub(super) fn verified(
    env: &Environment,
    lease: &StorageLease,
    tool: Tool,
    id: &str,
    e: &Entry,
    explicit: bool,
) -> Result<bool> {
    let live = env.path("/root").join(tool.persistence().state);
    let (saved, staging) = crate::generations::recovery_root(env, lease, tool)?;
    if !permitted(env, tool, &e.cwd, e.preferences.restricted)? {
        return Err(INVALID_RECORD);
    }
    let days = if explicit {
        env.settings()?.closed_session_days
    } else {
        0
    };
    let index = read_index(saved.join(FILE), tool, days, timestamp()?)?;
    let matches = |s: &Session| {
        s.session_id == id && s.cwd == e.original && (explicit || s.state == State::Open)
    };
    if index.tool != tool
        || index.version != 1
        || !index.sessions.iter().any(matches)
        || !read(env, tool, days, timestamp()?)?
            .sessions
            .iter()
            .any(matches)
    {
        return Err(INVALID_RECORD);
    }
    let transcripts = staging
        .as_ref()
        .map(|temp| temp.path().join(tool.persistence().state))
        .unwrap_or(saved);
    Ok(transcript_at(&transcripts, tool, id, &e.original, true)?
        && transcript(&live, tool, id, &e.original)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pi_requires_a_unique_matching_header_and_no_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("sessions/project");
        fs::create_dir_all(&dir).unwrap();
        let first = dir.join("time_abc.jsonl");
        fs::write(
            &first,
            r#"{"type":"session","version":3,"id":"abc","cwd":"/work"}"#,
        )
        .unwrap();
        assert_eq!(
            transcript_file(temp.path(), Tool::Pi, "abc", "/work").unwrap(),
            Some(first.clone())
        );
        assert!(transcript(temp.path(), Tool::Pi, "abc", "/other").is_err());
        fs::copy(&first, dir.join("copy_abc.jsonl")).unwrap();
        assert!(transcript(temp.path(), Tool::Pi, "abc", "/work").is_err());
        assert!(
            Preferences::parse(Tool::Pi, "abc", &["--session", "abc", "do something"]).is_none()
        );
        assert!(
            Preferences::parse(Tool::Pi, "abc", &["--session", "/tmp/time_abc.jsonl"]).is_some()
        );
    }

    #[test]
    fn opencode_checks_committed_identity_without_writing_to_the_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("data/opencode");
        fs::create_dir_all(&dir).unwrap();
        let db = rusqlite::Connection::open(dir.join("opencode.db")).unwrap();
        db.execute_batch("CREATE TABLE session_v2(id,directory,parent_id,time_archived); INSERT INTO session_v2 VALUES('ses_a','/work',NULL,NULL),('ses_b','/work','ses_a',NULL),('ses_c','/work',NULL,1)").unwrap();
        drop(db);
        use std::os::fd::AsRawFd;
        let lease = fs::File::open(root).unwrap();
        let anchor = PathBuf::from(format!("/proc/self/fd/{}/.", lease.as_raw_fd()));
        let nested = anchor.join("saved");
        fs::create_dir(&nested).unwrap();
        fs::rename(root.join("data"), nested.join("data")).unwrap();
        let check = |id, cwd| transcript_at(&nested, Tool::Opencode, id, cwd, true).unwrap();
        assert!(check("ses_a", "/work"));
        assert!(!check("ses_a", "/other"));
        for id in ["ses_b", "ses_c", "ses_missing"] {
            assert!(!check(id, "/work"))
        }
        assert_eq!(
            fs::read_dir(nested.join("data/opencode")).unwrap().count(),
            1
        );
        assert!(
            Preferences::parse(
                Tool::Opencode,
                "ses_a",
                &["--standalone", "--session", "ses_a"]
            )
            .is_some()
        );
        assert!(Preferences::parse(Tool::Opencode, "ses_a", &["--session", "ses_b"]).is_none());
        assert!(Preferences::parse(Tool::Opencode, "ses_a", &["run", "hello"]).is_none());
    }

    #[test]
    fn opencode_permissions_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let policy = temp.path().join("opencode.json");
        for rule in [
            r#"{"permission":"allow"}"#,
            r#"{"agent":{"build":{"permission":{"bash":{"*":"allow"}}}}}"#,
            r#"{"tools":{"edit":true}}"#,
        ] {
            fs::write(&policy, rule).unwrap();
            assert!(!opencode_policy(temp.path()).unwrap());
        }
        fs::write(&policy, r#"{"permission":{"bash":"ask","edit":"deny"}}"#).unwrap();
        assert!(opencode_policy(temp.path()).unwrap());
    }

    #[test]
    fn restricted_profile_round_trips_only_complete_known_flags() {
        let old: Preferences = serde_json::from_str("{}").unwrap();
        assert!(!old.restricted);
        for (tool, flags) in [
            (Tool::Claude, vec!["--permission-mode", "plan"]),
            (
                Tool::Codex,
                vec!["--sandbox", "read-only", "--ask-for-approval", "on-request"],
            ),
        ] {
            let prefs = Preferences::parse(tool, "abc", &flags).unwrap();
            assert!(prefs.restricted);
            let mut args = vec![tool.resume_flag().to_owned(), "abc".to_owned()];
            prefs.append(tool, &mut args).unwrap();
            assert_eq!(args[2..], flags);
            let argv = args.iter().map(String::as_str).collect::<Vec<_>>();
            assert!(Preferences::parse(tool, "abc", &argv).unwrap().restricted);
            for extra in [
                flags.clone(),
                vec!["prompt"],
                vec![tool.resume_flag(), "abc"],
            ] {
                let mut duplicate = argv.clone();
                duplicate.extend(extra);
                assert!(Preferences::parse(tool, "abc", &duplicate).is_none());
            }
            assert!(Preferences::parse(tool, "abc", &flags[..flags.len() - 1]).is_none());
            assert!(!prefs.valid(Tool::Pi));
            assert!(!prefs.valid(Tool::Opencode));
        }
        assert!(Preferences::parse(Tool::Codex, "abc", &["--sandbox", "read-only"]).is_none());
        assert!(Preferences::parse(Tool::Claude, "abc", &["--permission-mode", "auto"]).is_none());
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn restricted_profile_overrides_only_known_user_defaults() {
        let root = tempfile::tempdir_in("/tmp").unwrap();
        fs::write(
            root.path().join(".ai-cli-manager-fixture"),
            "ai-cli-manager-fixture-v1\n",
        )
        .unwrap();
        let env = Environment::fixture(root.path()).unwrap();
        for (tool, file, accepted, blocked) in [
            (
                Tool::Claude,
                ".claude/settings.json",
                r#"{"permissions":{"defaultMode":"auto"}}"#,
                vec![
                    r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
                    r#"{"permissions":{"defaultMode":"auto","allow":["Bash(*)"]}}"#,
                ],
            ),
            (
                Tool::Codex,
                ".codex/config.toml",
                "sandbox_mode='danger-full-access'\napproval_policy='on-request'",
                vec![
                    "approval_policy='never'",
                    "profile='overridden'",
                    "default_permissions='unsafe'",
                ],
            ),
        ] {
            let user = env.path("/root").join(file);
            let project = env.path("/root/work").join(file);
            fs::create_dir_all(user.parent().unwrap()).unwrap();
            fs::create_dir_all(project.parent().unwrap()).unwrap();
            fs::write(&user, accepted).unwrap();
            assert!(!permitted(&env, tool, "/root/work", false).unwrap());
            assert!(permitted(&env, tool, "/root/work", true).unwrap());
            fs::write(&project, accepted).unwrap();
            assert!(!permitted(&env, tool, "/root/work", true).unwrap());
            fs::remove_file(project).unwrap();
            for config in blocked {
                fs::write(&user, config).unwrap();
                assert!(!permitted(&env, tool, "/root/work", true).unwrap());
            }
        }
    }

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
