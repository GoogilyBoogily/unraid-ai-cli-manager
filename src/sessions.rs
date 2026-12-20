use crate::{
    domain::{Context, ManagerError, Result, Tool},
    environment::Environment,
    generations::timestamp,
    jobs,
    process::{self, ProcessIdentity},
    tools::AgentPersistence,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(crate) mod recovery;
use recovery::codex::{Resume, Resumes};
pub(crate) const FILE: &str = ".ai-cli-manager-sessions.json";
const LIMIT: u64 = 8 * 1024 * 1024;
const INVALID: ManagerError =
    ManagerError::Rejected("invalid_sessions", "invalid session metadata");
#[derive(Deserialize, Clone, Copy)]
enum Event {
    SessionStart,
    Stop,
    SessionEnd,
}
#[derive(Deserialize)]
struct Hook {
    hook_event_name: Event,
    session_id: String,
    cwd: String,
    reason: Option<String>,
}
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum State {
    Open,
    Closed,
    Ended,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Session {
    session_id: String,
    cwd: String,
    last_activity: u64,
    state: State,
    boot: String,
    owner: Option<ProcessIdentity>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    #[serde(skip)]
    expired: bool,
    version: u8,
    tool: Tool,
    sessions: Vec<Session>,
}

fn valid(id: &str, cwd: &str) -> bool {
    (1..=128).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && cwd.starts_with('/')
        && cwd.len() <= 4096
        && !cwd.chars().any(char::is_control)
}
fn boot() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .context("cannot verify boot identity")?
        .trim()
        .to_owned())
}
fn location(environment: &Environment, tool: Tool) -> Result<PathBuf> {
    let state = environment.path("/root").join(tool.persistence().state);
    if !state
        .symlink_metadata()
        .context("cannot inspect live state")?
        .is_dir()
    {
        return Err(INVALID);
    }
    Ok(state.join(FILE))
}
fn read(environment: &Environment, tool: Tool, days: u16, now: u64) -> Result<Index> {
    read_index(location(environment, tool)?, tool, days, now)
}
fn read_index(path: PathBuf, tool: Tool, days: u16, now: u64) -> Result<Index> {
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Index {
                expired: false,
                version: 1,
                tool,
                sessions: Vec::new(),
            });
        }
        Err(error) if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
            return Err(INVALID);
        }
        Err(source) => {
            return Err(ManagerError::Io {
                context: "cannot read session metadata",
                source,
            });
        }
    };
    let metadata = file.metadata().context("cannot inspect session metadata")?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(INVALID);
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .context("cannot read session metadata")?;
    if bytes.len() as u64 > LIMIT {
        return Err(INVALID);
    }
    let mut index: Index = serde_json::from_slice(&bytes)?;
    let mut ids = std::collections::HashSet::new();
    if index.version != 1
        || index.tool != tool
        || index.sessions.iter().any(|s| {
            !valid(&s.session_id, &s.cwd) || !ids.insert(&s.session_id) || s.boot.len() != 36
        })
    {
        return Err(INVALID);
    }
    let original = index.sessions.len();
    index.sessions.retain(|session| {
        session.state == State::Open
            || now.saturating_sub(session.last_activity) < u64::from(days) * 86400
    });
    index.expired = original != index.sessions.len();
    Ok(index)
}
fn lock(environment: &Environment, tool: Tool) -> Result<fs::File> {
    let path = environment.path(format!("/run/ai-cli-manager/{}-sessions.lock", tool.name()));
    let until = Instant::now() + Duration::from_millis(250);
    loop {
        match jobs::lock_file(&path) {
            Err(error) if error.code() == "busy" && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5))
            }
            result => return result,
        }
    }
}

pub(crate) fn observe(environment: &Environment, tool: Tool, days: u16) -> Result<()> {
    use std::io::IsTerminal;
    if std::env::var_os("AIM_AUTH_SESSION").is_some() {
        return Ok(());
    }
    let Some(hooks) = &tool.adapter().hooks else {
        return Ok(());
    };
    if io::stdin().is_terminal() {
        return Ok(());
    }
    let mut bytes = Vec::new();
    io::stdin()
        .take(65537)
        .read_to_end(&mut bytes)
        .context("cannot read session hook")?;
    if bytes.is_empty() {
        return Ok(());
    }
    if bytes.len() > 65536 {
        return Err(INVALID);
    }
    let hook: Hook = serde_json::from_slice(&bytes)?;
    if !valid(&hook.session_id, &hook.cwd) {
        return Err(INVALID);
    }
    if !environment.path(tool.marker()).is_file() {
        return Ok(());
    }
    let origin = process::agent_ancestor(environment, tool)?;
    let daemon = matches!(origin, process::HookOrigin::Daemon);
    let owner = match origin {
        process::HookOrigin::Client(pid) => Some(pid),
        process::HookOrigin::Daemon if tool == Tool::Codex => {
            let resumes = Resumes::scan(environment)?;
            match resumes.get(environment, &hook.session_id, &hook.cwd) {
                Some(Resume::Unique(pid, _)) => Some(pid.clone()),
                _ => None,
            }
        }
        _ => None,
    };
    let boot = boot()?;
    let _lock = lock(environment, tool)?;
    let now = timestamp()?;
    let mut index = match read(environment, tool, days, now) {
        Ok(index) => index,
        Err(ManagerError::Json(_) | ManagerError::Rejected("invalid_sessions", _)) => {
            let path = location(environment, tool)?;
            if !path
                .symlink_metadata()
                .context("cannot inspect damaged session index")?
                .is_file()
            {
                return Err(INVALID);
            }
            let directory = environment.path("/root/.ai-cli-manager/session-recovery");
            crate::environment::private_directory(&directory)?;
            let recovery = tempfile::Builder::new()
                .prefix(tool.name())
                .tempdir_in(directory)
                .context("cannot preserve damaged index")?;
            fs::rename(path, recovery.path().join("damaged.json"))
                .context("cannot quarantine damaged index")?;
            let _preserved = recovery.keep();
            crate::environment::write_bytes(
                &environment.path(format!(
                    "/run/ai-cli-manager/{}-index-recovered",
                    tool.name()
                )),
                b"recovered",
            )?;
            read(environment, tool, days, now)?
        }
        Err(error) => return Err(error),
    };
    let reported_cwd = hook.cwd.clone();
    let mut cwd = hook.cwd;
    let event = hook.hook_event_name;
    let mut conflict = false;
    if let Some(position) = index
        .sessions
        .iter()
        .position(|s| s.session_id == hook.session_id)
    {
        let previous = index.sessions.remove(position);
        if previous.boot == boot
            && previous.owner != owner
            && let Some(previous_owner) = &previous.owner
            && client_alive(environment, tool, previous_owner)? == Some(true)
        {
            conflict = true;
            if !matches!(event, Event::SessionStart) {
                drop(_lock);
                return recovery::conflict(environment, tool, &hook.session_id);
            }
        }
        cwd = previous.cwd;
    }
    let state = match hook.hook_event_name {
        Event::SessionStart | Event::Stop => State::Open,
        Event::SessionEnd
            if hook
                .reason
                .as_deref()
                .is_some_and(|reason| hooks.close_reasons.contains(&reason)) =>
        {
            State::Closed
        }
        Event::SessionEnd => State::Ended,
    };
    let mut update = Session {
        session_id: hook.session_id,
        cwd,
        last_activity: now,
        state,
        boot,
        owner,
    };
    if state == State::Open || days > 0 {
        index.sessions.insert(0, update.clone());
    }
    write_index(environment, tool, &index)?;
    drop(_lock);
    // The daemon can serve other clients. A matching resume request is
    // useful in the session list but cannot acknowledge a recovery claim.
    if daemon {
        update.owner = None;
    }
    update.cwd = reported_cwd;
    if std::env::var_os("AIM_PROVIDER_SESSION").is_some() {
        return recovery::conflict(environment, tool, &update.session_id);
    }
    recovery::observe(environment, tool, &update, event, conflict)
}

fn write_index(environment: &Environment, tool: Tool, index: &Index) -> Result<()> {
    let bytes = serde_json::to_vec(index)?;
    if bytes.len() as u64 > LIMIT {
        return Err(ManagerError::Rejected(
            "sessions_full",
            "session metadata exceeds 8 MiB",
        ));
    }
    write_live(&location(environment, tool)?, &bytes)
}

pub(crate) const TEMP_PREFIX: &str = ".ai-cli-manager-session-tmp-";
fn write_live(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut staged = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempfile_in(path.parent().ok_or(INVALID)?)
        .context("cannot stage session metadata")?;
    staged
        .write_all(bytes)
        .context("cannot write session metadata")?;
    staged
        .as_file()
        .sync_all()
        .context("cannot sync session metadata")?;
    staged.persist(path).map_err(|error| ManagerError::Io {
        context: "cannot publish session metadata",
        source: error.error,
    })?;
    fs::File::open(path.parent().ok_or(INVALID)?)
        .context("cannot open session directory")?
        .sync_all()
        .context("cannot sync session directory")
}

pub(crate) fn snapshot(environment: &Environment, tool: Tool, destination: &Path) -> Result<()> {
    let days = environment.settings()?.closed_session_days;
    let guard = lock(environment, tool)?;
    let path = location(environment, tool)?;
    if !crate::tools::entry_exists(&path)? {
        return Ok(());
    }
    let warning = environment.path(format!("/run/ai-cli-manager/{}-index-invalid", tool.name()));
    let index = match read(environment, tool, days, timestamp()?) {
        Ok(index) => index,
        Err(ManagerError::Json(_) | ManagerError::Rejected("invalid_sessions", _)) => {
            crate::environment::write_bytes(&warning, b"invalid")?;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if warning.exists() {
        fs::remove_file(warning).context("cannot clear session index warning")?;
    }
    let filtered = serde_json::to_vec(&index)?;
    if index.expired {
        write_live(&path, &filtered)?;
    }
    drop(guard);
    crate::environment::replace_bytes(
        &destination.join(tool.persistence().state).join(FILE),
        &filtered,
    )
}

fn client_alive(env: &Environment, tool: Tool, pid: &ProcessIdentity) -> Result<Option<bool>> {
    if !process::alive(pid)? {
        return Ok(Some(false));
    }
    // Older indexes could store the shared Codex daemon as the owner.
    if tool == Tool::Codex {
        let exe = fs::read_link(format!("/proc/{}/exe", pid.identifier))
            .context("cannot inspect Codex executable")?;
        if !process::codex_client(env, &exe) {
            return Ok(None);
        }
    }
    Ok(Some(true))
}

pub(crate) fn list(environment: &Environment, tool: Tool, offset: u32) -> Result<Value> {
    let settings = environment.settings()?;
    if !settings.tool(tool).initialized || !environment.path(tool.marker()).is_file() {
        return Err(ManagerError::Rejected(
            "initialization_required",
            "restore this tool before listing sessions",
        ));
    }
    let boot = boot()?;
    let index = read(
        environment,
        tool,
        settings.closed_session_days,
        timestamp()?,
    )?;
    let recovery = recovery::summary(environment, tool)?;
    let resumes = if tool == Tool::Codex && !index.sessions.is_empty() {
        Resumes::scan(environment)?
    } else {
        Resumes::default()
    };
    let mut rows = Vec::new();
    for session in index.sessions.iter().skip(offset as usize).take(20) {
        let state = match session.state {
            State::Closed => "closed",
            State::Ended => "ended",
            State::Open if session.boot != boot => "interrupted",
            State::Open => match &session.owner {
                Some(owner) => match client_alive(environment, tool, owner) {
                    Ok(Some(true)) => "running",
                    Ok(Some(false)) => "interrupted",
                    _ => "unconfirmed",
                },
                None => "unconfirmed",
            },
        };
        let state = match resumes.get(environment, &session.session_id, &session.cwd) {
            Some(Resume::Unique(pid, _))
                if state == "running" && session.owner.as_ref() != Some(pid) =>
            {
                "unconfirmed"
            }
            Some(Resume::Unique(pid, _))
                if session.boot != boot || session.owner.as_ref() != Some(pid) =>
            {
                "resuming"
            }
            Some(Resume::Ambiguous) => "unconfirmed",
            // Managed Stop can finish before a SessionEnd hook runs.
            _ if matches!(state, "interrupted" | "ended") && recovery.stopped(session) => "closed",
            _ => state,
        };
        let record = recovery.record(&session.session_id, &boot);
        let command = tool.adapter().hooks.as_ref().and_then(|hooks| {
            let prefix = hooks.resume?;
            let mut command = format!("{prefix} {}", session.session_id);
            if record["preferences"]["restricted"] == true {
                command.push(' ');
                command.push_str(&recovery::restricted_args(tool)?.join(" "));
            }
            Some(command)
        });
        rows.push(json!({"recovery":record,"session_id":session.session_id,"cwd":session.cwd,"last_activity":session.last_activity,"state":state,
            "resume":command}));
    }
    Ok(
        json!({"schema_version":1,"recovery_dirty":recovery.dirty,"tool":tool,"sessions":rows,"total":index.sessions.len(),"offset":offset}),
    )
}
