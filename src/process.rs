use crate::{
    domain::{Context, ManagerError, Result},
    environment::Environment,
};
use rustix::process::{Pid, PidfdFlags, Signal, WaitOptions};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    io::{self, Read},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProcessIdentity {
    pub(crate) identifier: u32,
    pub(crate) start_ticks: u64,
}

fn process_info(identifier: u32) -> Result<Option<(ProcessIdentity, u32)>> {
    read_identity(
        identifier,
        fs::read_to_string(format!("/proc/{identifier}/stat")),
    )
}

fn read_identity(
    identifier: u32,
    stat: io::Result<String>,
) -> Result<Option<(ProcessIdentity, u32)>> {
    let contents = match stat {
        Ok(contents) => contents,
        // procfs returns ENOENT before open and ESRCH if the process
        // disappears between opening its stat file and reading it.
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) =>
        {
            return Ok(None);
        }
        Err(source) => {
            return Err(ManagerError::Io {
                context: "cannot inspect owned process",
                source,
            });
        }
    };
    let fields: Vec<_> = contents
        .rsplit_once(')')
        .ok_or(ManagerError::Rejected(
            "process_identity",
            "invalid process identity record",
        ))?
        .1
        .split_whitespace()
        .collect();
    if matches!(fields.first(), Some(&"Z" | &"X")) {
        return Ok(None);
    }
    let parent =
        fields
            .get(1)
            .and_then(|value| value.parse().ok())
            .ok_or(ManagerError::Rejected(
                "process_identity",
                "missing process parent",
            ))?;
    let start_ticks =
        fields
            .get(19)
            .and_then(|value| value.parse().ok())
            .ok_or(ManagerError::Rejected(
                "process_identity",
                "missing process start time",
            ))?;
    Ok(Some((
        ProcessIdentity {
            identifier,
            start_ticks,
        },
        parent,
    )))
}

pub(crate) enum HookOrigin {
    Client(ProcessIdentity),
    Daemon,
    Unknown,
}

pub(crate) fn agent_ancestor(
    environment: &Environment,
    tool: crate::domain::Tool,
) -> Result<HookOrigin> {
    let prefix = environment
        .path("/root")
        .join(crate::tools::AgentPersistence::persistence(tool).package);
    let mut pid = std::process::id();
    for _ in 0..12 {
        let Some((identity, parent)) = process_info(pid)? else {
            break;
        };
        if let Ok(path) = fs::read_link(format!("/proc/{pid}/exe"))
            && path.starts_with(&prefix)
        {
            if !alive(&identity)? {
                break;
            }
            if crate::operations::daemon_manifest(environment, tool, &path).is_some() {
                return Ok(HookOrigin::Daemon);
            }
            if tool == crate::domain::Tool::Codex && !codex_client(environment, &path) {
                break;
            }
            return Ok(HookOrigin::Client(identity));
        }
        if parent <= 1 {
            break;
        }
        pid = parent;
    }
    Ok(HookOrigin::Unknown)
}

pub(crate) fn codex_client(env: &Environment, executable: &Path) -> bool {
    let releases = env
        .path("/root")
        .join(crate::domain::Tool::Codex.adapter().releases);
    executable
        .strip_prefix(releases)
        .is_ok_and(|path| path.components().count() == 3 && path.ends_with("bin/codex"))
}

pub(crate) fn identity(identifier: u32) -> Result<ProcessIdentity> {
    process_info(identifier)?
        .map(|entry| entry.0)
        .ok_or(ManagerError::Rejected(
            "process_gone",
            "owned process has exited",
        ))
}

pub(crate) fn alive(expected: &ProcessIdentity) -> Result<bool> {
    Ok(process_info(expected.identifier)?
        .is_some_and(|entry| entry.0.start_ticks == expected.start_ticks))
}

fn descendants() -> Result<Vec<ProcessIdentity>> {
    let mut pending = vec![std::process::id()];
    let mut owned = Vec::new();
    while let Some(parent) = pending.pop() {
        let tasks = match fs::read_dir(format!("/proc/{parent}/task")) {
            Ok(tasks) => tasks,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(source) => {
                return Err(ManagerError::Io {
                    context: "cannot enumerate worker threads",
                    source,
                });
            }
        };
        for task in tasks {
            let path = task
                .context("cannot inspect worker thread")?
                .path()
                .join("children");
            let children = match fs::read_to_string(path) {
                Ok(children) => children,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if parent == std::process::id() {
                        return scan_process_table();
                    }
                    continue;
                }
                Err(source) => {
                    return Err(ManagerError::Io {
                        context: "cannot inspect worker children",
                        source,
                    });
                }
            };
            for child in children.split_whitespace() {
                let identifier = child.parse().map_err(|_| {
                    ManagerError::Rejected("process_identity", "invalid child process identifier")
                })?;
                if let Some((identity, current_parent)) = process_info(identifier)?
                    && current_parent == parent
                {
                    pending.push(identifier);
                    owned.push(identity);
                }
            }
        }
    }
    Ok(owned)
}

fn scan_process_table() -> Result<Vec<ProcessIdentity>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir("/proc").context("cannot enumerate owned processes")? {
        let entry = entry.context("cannot read process directory")?;
        if let Some(identifier) = entry
            .file_name()
            .to_str()
            .and_then(|value| value.parse::<u32>().ok())
            && let Some(info) = process_info(identifier)?
        {
            entries.push(info);
        }
    }
    let mut owned = HashSet::from([std::process::id()]);
    loop {
        let before = owned.len();
        for (process, parent) in &entries {
            if owned.contains(parent) {
                owned.insert(process.identifier);
            }
        }
        if owned.len() == before {
            break;
        }
    }
    Ok(entries
        .into_iter()
        .filter(|entry| {
            entry.0.identifier != std::process::id() && owned.contains(&entry.0.identifier)
        })
        .map(|entry| entry.0)
        .collect())
}

fn signal(process: &ProcessIdentity, signal: Signal) -> Result<()> {
    if process.identifier <= 1 || !alive(process)? {
        return Ok(());
    }
    let identifier = Pid::from_raw(process.identifier as i32).ok_or(ManagerError::Rejected(
        "process_identity",
        "invalid process identifier",
    ))?;
    let descriptor = match rustix::process::pidfd_open(identifier, PidfdFlags::empty()) {
        Ok(descriptor) => descriptor,
        Err(rustix::io::Errno::SRCH) => return Ok(()),
        Err(error) => {
            return Err(ManagerError::Io {
                context: "cannot open stable process handle",
                source: error.into(),
            });
        }
    };
    if !alive(process)? {
        return Ok(());
    }
    match rustix::process::pidfd_send_signal(descriptor, signal) {
        Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
        Err(error) => Err(ManagerError::Io {
            context: "cannot signal owned process",
            source: error.into(),
        }),
    }
}

pub(crate) fn enable_subreaper() -> Result<()> {
    rustix::process::set_child_subreaper(Some(Pid::INIT))
        .map_err(io::Error::from)
        .context("cannot supervise detached descendants")
}

pub(crate) fn reap() -> Result<()> {
    loop {
        match rustix::process::wait(WaitOptions::NOHANG) {
            Ok(Some(_)) => continue,
            Ok(None) | Err(rustix::io::Errno::CHILD) => return Ok(()),
            Err(error) => {
                return Err(ManagerError::Io {
                    context: "cannot reap owned descendants",
                    source: error.into(),
                });
            }
        }
    }
}

pub(crate) fn drain_descendants(deadline: Instant) -> Result<()> {
    let escalation = Instant::now()
        + Duration::from_millis(50).min(deadline.saturating_duration_since(Instant::now()) / 3);
    loop {
        let processes = descendants()?;
        if processes.is_empty() {
            reap()?;
            if descendants()?.is_empty() {
                return Ok(());
            }
            continue;
        }
        for process in processes {
            signal(
                &process,
                if Instant::now() >= escalation {
                    Signal::KILL
                } else {
                    Signal::TERM
                },
            )?;
        }
        reap()?;
        if Instant::now() >= deadline {
            let remaining = descendants()?;
            if remaining.is_empty() {
                return Ok(());
            }
            return Err(ManagerError::Rejected(
                "descendants_alive",
                "owned descendants have not exited; shutdown is not drained",
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn finish_children(deadline: Instant) -> Result<()> {
    loop {
        reap()?;
        if descendants()?.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return drain_descendants(deadline);
        }
        thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) struct CommandOutput {
    pub(crate) success: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

pub(crate) fn run_path(
    environment: &Environment,
    program: &Path,
    arguments: &[OsString],
    deadline: Instant,
    cancellation: Option<&Path>,
    home: Option<&Path>,
) -> Result<CommandOutput> {
    enable_subreaper()?;
    let mut stdout = tempfile::tempfile().context("cannot create private command output")?;
    let mut stderr = tempfile::tempfile().context("cannot create private command diagnostics")?;
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(
            stdout
                .try_clone()
                .context("cannot duplicate command output")?,
        )
        .stderr(
            stderr
                .try_clone()
                .context("cannot duplicate command diagnostics")?,
        )
        .process_group(0);
    if let Some(isolated) = home {
        command.env_clear();
        if environment.cancel_on_stop {
            command
                .current_dir(isolated)
                .env("SKILLSHARE_AUTO_UPDATE_CHECK", "false")
                .env("DO_NOT_TRACK", "1");
        }
    }
    let default_home = environment.path("/root");
    let home = home.unwrap_or(&default_home);
    command
        .env("HOME", home)
        .env("CODEX_HOME", home.join(".codex"))
        .env("CODEX_INSTALL_DIR", home.join(".local/bin"))
        .env("CODEX_NON_INTERACTIVE", "1")
        .env_remove("CODEX_INSTALL_DAEMON_ONLY")
        .env_remove("CODEX_INSTALL_DEFER_SELECTION")
        .env_remove("CODEX_INSTALL_IF_CURRENT")
        .env_remove("CODEX_INSTALL_IF_LATEST")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .env_remove("TAR_OPTIONS")
        .env_remove("GZIP")
        .env("LC_ALL", "C")
        .env("DISABLE_AUTOUPDATER", "1")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    let mut child = command.spawn().context("cannot start command")?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    let work_deadline = deadline - (remaining / 4).min(Duration::from_secs(2));
    let status = loop {
        if let Some(status) = child.try_wait().context("cannot wait for command")? {
            break status;
        }
        let cancelled = cancellation.is_some_and(Path::exists)
            || (environment.cancel_on_stop && environment.stopping());
        let too_large = stdout
            .metadata()
            .context("cannot inspect command output")?
            .len()
            > 1_048_576
            || stderr
                .metadata()
                .context("cannot inspect command diagnostics")?
                .len()
                > 1_048_576;
        if cancelled || too_large || Instant::now() >= work_deadline {
            drain_descendants(deadline)?;
            return Err(ManagerError::Rejected(
                if cancelled {
                    "cancelled"
                } else if too_large {
                    "output_limit"
                } else {
                    "deadline_exceeded"
                },
                "command stopped before completion",
            ));
        }
        thread::sleep(Duration::from_millis(5));
    };
    if !descendants()?.is_empty() {
        drain_descendants(deadline)?;
        return Err(ManagerError::Rejected(
            "unexpected_descendants",
            "command left background descendants; they were terminated",
        ));
    }
    use std::io::{Seek, SeekFrom};
    stdout
        .seek(SeekFrom::Start(0))
        .context("cannot read command output")?;
    stderr
        .seek(SeekFrom::Start(0))
        .context("cannot read command diagnostics")?;
    let mut output = Vec::new();
    let mut diagnostics = Vec::new();
    stdout
        .take(1_048_576)
        .read_to_end(&mut output)
        .context("cannot collect command output")?;
    stderr
        .take(1_048_576)
        .read_to_end(&mut diagnostics)
        .context("cannot collect command diagnostics")?;
    Ok(CommandOutput {
        success: status.success(),
        stdout: output,
        stderr: diagnostics,
    })
}

pub(crate) fn run_checked(
    environment: &Environment,
    name: &str,
    arguments: &[OsString],
    deadline: Instant,
) -> Result<Vec<u8>> {
    let output = run_path(
        environment,
        &environment.program(name)?,
        arguments,
        deadline,
        None,
        None,
    )?;
    if !output.success {
        return Err(ManagerError::Rejected(
            "command_failed",
            "required command failed",
        ));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaped_process_is_absent_even_if_stat_was_already_open() {
        let mut child = Command::new("/bin/true").spawn().unwrap();
        let pid = child.id();
        let mut stat = fs::File::open(format!("/proc/{pid}/stat")).unwrap();
        child.wait().unwrap();
        let mut text = String::new();
        let result = stat.read_to_string(&mut text).map(|_| text);
        assert_eq!(read_identity(pid, result).unwrap(), None);
        assert!(read_identity(pid, Err(io::ErrorKind::PermissionDenied.into())).is_err());
        assert!(read_identity(pid, Ok("invalid".into())).is_err());
    }
}
