use super::*;

pub(in crate::sessions) enum Resume {
    Unique(ProcessIdentity, PathBuf),
    Ambiguous,
}

#[derive(Default)]
pub(in crate::sessions) struct Resumes(BTreeMap<String, Resume>);

impl Resumes {
    pub(in crate::sessions) fn scan(env: &Environment) -> Result<Self> {
        let mut resumes = Self::default();
        for (pid, exe) in tools::running_processes(env, Tool::Codex)? {
            if !process::codex_client(env, &exe) {
                continue;
            }
            let proc = PathBuf::from(format!("/proc/{}", pid.identifier));
            let Ok(bytes) = fs::read(proc.join("cmdline")) else {
                continue;
            };
            let Ok(argv) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let args = argv.split_terminator('\0').skip(1).collect::<Vec<_>>();
            let ["resume", id, ..] = args.as_slice() else {
                continue;
            };
            // A second client requesting this ID makes attribution unsafe,
            // even if its flags or directory differ from the first client's.
            let candidate = match proc.join("cwd").read_link() {
                Ok(cwd)
                    if Preferences::parse(Tool::Codex, id, &args).is_some()
                        && evidence::terminal(&proc).unwrap_or(false)
                        && proc.join("exe").read_link().ok() == Some(exe)
                        && process::alive(&pid)? =>
                {
                    Resume::Unique(pid, cwd)
                }
                _ => Resume::Ambiguous,
            };
            resumes
                .0
                .entry((*id).to_owned())
                .and_modify(|entry| *entry = Resume::Ambiguous)
                .or_insert(candidate);
        }
        Ok(resumes)
    }

    pub(in crate::sessions) fn get(
        &self,
        env: &Environment,
        id: &str,
        cwd: &str,
    ) -> Option<&Resume> {
        self.0.get(id).filter(|candidate| match candidate {
            Resume::Unique(_, project) => *project == env.path(cwd),
            Resume::Ambiguous => true,
        })
    }
}

// Codex 0.177.4 queues SessionStart until a turn. A managed standalone
// resume can instead show that the client owns this thread's exclusive
// writer lock and has the verified rollout open, without sending input.
fn owns_files(proc: &Path, pid: u32, lock: &Path, rollout: &Path) -> io::Result<bool> {
    let mut writing = false;
    let mut opened = false;
    for fd in fs::read_dir(proc.join("fd"))?.take(4096) {
        let fd = fd?;
        let Ok(target) = fd.path().read_link() else {
            continue;
        };
        if target == rollout {
            opened = true;
        } else if target == lock {
            let info = fs::read_to_string(proc.join("fdinfo").join(fd.file_name()))?;
            writing |= fd.path().read_link().as_deref().ok() == Some(lock)
                && info.lines().any(|line| {
                    let mut words = line.split_whitespace();
                    words.next() == Some("lock:")
                        && words.next().is_some()
                        && words.next() == Some("FLOCK")
                        && words.next() == Some("ADVISORY")
                        && words.next() == Some("WRITE")
                        && words.next().and_then(|v| v.parse::<u32>().ok()) == Some(pid)
                });
        }
    }
    Ok(writing && opened)
}

pub(super) fn confirm_idle(env: &Environment, id: &str, entry: &Entry, now: u64) -> Result<bool> {
    let Some(owner) = &entry.owner else {
        return Ok(false);
    };
    let proc = PathBuf::from(format!("/proc/{}", owner.identifier));
    let home = env.path("/root/.codex");
    let writer = home.join("thread-writer-locks").join(format!("{id}.lock"));
    let resumes = Resumes::scan(env)?;
    if !tools::entry_exists(&writer)?
        || !writer
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.nlink() == 1)
        || !matches!(resumes.get(env, id, &entry.cwd), Some(Resume::Unique(pid, _)) if pid == owner)
        || evidence::project(env, &entry.cwd)? != Some((entry.inode, entry.mount.clone()))
    {
        return Ok(false);
    }
    let mut expected = vec!["resume".to_owned(), id.to_owned()];
    entry
        .preferences
        .append_managed(Tool::Codex, &mut expected)?;
    let Ok(cmd) = fs::read(proc.join("cmdline")) else {
        return Ok(false);
    };
    if !cmd
        .strip_suffix(&[0])
        .unwrap_or(&cmd)
        .split(|byte| *byte == 0)
        .skip(1)
        .eq(expected.iter().map(String::as_bytes))
    {
        return Ok(false);
    }
    let Some(rollout) = evidence::transcript_file(&home, Tool::Codex, id, &entry.original)? else {
        return Ok(false);
    };

    // Keep the index consistent with the journal for subsequent saves and
    // recovery cycles. Never create a session from a process observation.
    let _guard = lock(env, Tool::Codex)?;
    let mut index = read(env, Tool::Codex, env.settings()?.closed_session_days, now)?;
    let Some(session) = index
        .sessions
        .iter_mut()
        .find(|s| s.session_id == id && s.cwd == entry.original)
    else {
        return Ok(false);
    };
    if session.boot == entry.boot
        && let Some(other) = &session.owner
        && (other == owner && session.state != State::Open
            || other != owner && process::alive(other)?)
    {
        return Ok(false);
    }
    if !owns_files(&proc, owner.identifier, &writer, &rollout).unwrap_or(false)
        || !process::alive(owner)?
    {
        return Ok(false);
    }
    session.boot = entry.boot.clone();
    session.owner = Some(owner.clone());
    session.state = State::Open;
    session.last_activity = now;
    index
        .sessions
        .sort_by_key(|s| std::cmp::Reverse(s.last_activity));
    write_index(env, Tool::Codex, &index)?;
    Ok(true)
}
