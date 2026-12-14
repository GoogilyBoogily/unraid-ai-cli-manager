use crate::{
    configuration::read_optional,
    domain::{Context, JobState, ManagerError, Operation, Result, SaveProfile, Tool},
    environment::{Environment, private_directory, write_json},
    jobs,
    tools::AgentPersistence,
};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use serde_json::{Value, json};
use std::{
    fs, io,
    mem::MaybeUninit,
    os::{
        fd::OwnedFd,
        unix::{fs::FileTypeExt, net::UnixDatagram, process::CommandExt},
    },
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const DIRECTORY: &str = "/run/ai-cli-manager";
fn socket(environment: &Environment) -> PathBuf {
    environment.path(DIRECTORY).join("monitor.sock")
}

pub(crate) fn signal(environment: &Environment, tool: Tool) -> Result<Value> {
    let settings = environment.settings()?;
    if stopped(environment) || !settings.tool(tool).enabled {
        return Ok(json!({"queued":false}));
    }
    let observed = crate::sessions::observe(environment, tool, settings.closed_session_days);
    let status = environment.path(format!("/run/ai-cli-manager/{}-session-error", tool.name()));
    if let Err(error) = observed {
        crate::environment::write_bytes(&status, error.code().as_bytes())?;
    } else if status.exists() {
        fs::remove_file(status).context("cannot reset session warning")?;
    }
    let sender = UnixDatagram::unbound().context("cannot create signal socket")?;
    sender
        .set_nonblocking(true)
        .context("cannot bound hook delivery")?;
    match sender.send_to(tool.name().as_bytes(), socket(environment)) {
        Ok(_) => Ok(json!({"queued":true})),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::ConnectionRefused
                    | io::ErrorKind::WouldBlock
            ) =>
        {
            Ok(json!({"queued":false,"reason":"monitor_unavailable","fallback":"periodic_save"}))
        }
        Err(source) => Err(ManagerError::Io {
            context: "cannot deliver monitor signal",
            source,
        }),
    }
}

fn stopped(environment: &Environment) -> bool {
    environment.stopping()
        || (environment.fixture && !environment.path("/.ai-cli-manager-fixture").is_file())
}

pub(crate) fn running(environment: &Environment) -> Result<bool> {
    match jobs::lock_file(&environment.path(DIRECTORY).join("monitor.lock")) {
        Ok(_) => Ok(false),
        Err(ManagerError::Rejected("busy", _)) => Ok(true),
        Err(error) => Err(error),
    }
}

pub(crate) fn wait_stopped(environment: &Environment, deadline: Instant) -> Result<()> {
    while running(environment)? {
        if Instant::now() >= deadline {
            return Err(ManagerError::Rejected(
                "deadline_exceeded",
                "state monitor has not stopped",
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

pub(crate) fn watchdog(environment: &Environment) -> Result<Value> {
    let result = ensure_running(environment);
    let mut retries = json!({});
    if !stopped(environment)
        && let Err(error) = crate::skillshare::watchdog(environment)
        && error.code() != "busy"
    {
        retries["skillshare"] = json!(error.code());
    }
    if let Err(error) = crate::herdr::watchdog(environment) {
        retries["herdr"] = json!(error.code());
    }
    if !stopped(environment) {
        for tool in Tool::ALL {
            if let Err(error) = crate::operations::retry_deferred(environment, tool) {
                retries[tool.name()] = json!(error.code());
            }
        }
    }
    if retries != json!({}) {
        write_json(
            &environment.path(DIRECTORY).join("retry-errors.json"),
            &retries,
        )?;
        return Err(ManagerError::Rejected(
            "retry_failed",
            "inspect deferred update errors",
        ));
    }
    let errors = environment.path(DIRECTORY).join("retry-errors.json");
    if errors.is_file() {
        fs::remove_file(errors).context("cannot clear deferred update diagnostics")?;
    }
    result
}

fn ensure_running(environment: &Environment) -> Result<Value> {
    let directory = environment.path(DIRECTORY);
    let _watchdog = jobs::lock_file(&directory.join("watchdog.lock"))?;
    if stopped(environment)
        || running(environment)?
        || (!environment.path(DIRECTORY).join("array-started").is_file()
            && !environment.storage_available()?)
    {
        return Ok(json!({"started":false}));
    }
    let settings = environment.settings()?;
    if !Tool::ALL
        .iter()
        .any(|&tool| settings.tool(tool).initialized && settings.tool(tool).enabled)
    {
        return Ok(json!({"started":false}));
    }
    let history = directory.join("restarts.json");
    let mut attempts: Vec<u64> = match read_optional(&history)? {
        Some(bytes) => serde_json::from_slice(&bytes)?,
        None => vec![],
    };
    let now = crate::generations::timestamp()?;
    attempts.retain(|&time| now.saturating_sub(time) < 300);
    if attempts.len() >= 3 {
        return Err(ManagerError::Rejected(
            "restart_limit",
            "monitor restart limit reached",
        ));
    }
    attempts.push(now);
    write_json(&history, &attempts)?;
    Command::new(std::env::current_exe().context("cannot locate manager")?)
        .args(["__internal", "monitor"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start monitor")?;
    Ok(json!({"started":true}))
}

#[derive(Default)]
struct Pending {
    first: Option<Instant>,
    quiet: Option<Instant>,
    expedited: Option<Instant>,
}

impl Pending {
    fn change(&mut self, now: Instant, profile: SaveProfile, hook: bool) {
        let (quiet, limit, fast) = match profile {
            SaveProfile::Fast => (5, 60, 1),
            SaveProfile::Balanced => (30, 300, 5),
            SaveProfile::Conservative => (60, 600, 15),
        };
        let first = *self.first.get_or_insert(now);
        self.quiet =
            Some((now + Duration::from_secs(quiet)).min(first + Duration::from_secs(limit)));
        if hook {
            self.expedited
                .get_or_insert(now + Duration::from_secs(fast));
        }
    }
    fn due(&self, now: Instant) -> bool {
        [self.quiet, self.expedited]
            .into_iter()
            .flatten()
            .any(|deadline| deadline <= now)
    }
}

struct Watches {
    descriptor: OwnedFd,
    home: i32,
    state: i32,
    identity: Option<zeroize::Zeroizing<Vec<u8>>>,
    database: Option<std::path::PathBuf>,
    credential_parent: Option<i32>,
    launchers: i32,
}

impl Watches {
    fn open(environment: &Environment, tool: Tool) -> Result<Self> {
        let descriptor = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)
            .map_err(io::Error::from)
            .context("cannot initialize filesystem monitor")?;
        let flags = WatchFlags::ONLYDIR
            | WatchFlags::DONT_FOLLOW
            | WatchFlags::MODIFY
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVE
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVE_SELF;
        let watch = |path: &std::path::Path| {
            inotify::add_watch(&descriptor, path, flags)
                .map_err(io::Error::from)
                .context("cannot watch state directory")
        };
        let root = environment.path("/root");
        let home = watch(&root)?;
        let launchers = watch(&root.join(".local/bin"))?;
        let directory = root.join(tool.persistence().state);
        let state = watch(&directory)?;
        let credential_dir = tool
            .persistence()
            .credential
            .and_then(|p| root.join(p).parent().map(std::path::Path::to_path_buf));
        let mut credential_parent = (credential_dir.as_ref() == Some(&directory)).then_some(state);
        let mut pending = vec![directory.clone()];
        while let Some(parent) = pending.pop() {
            if stopped(environment) {
                break;
            }
            for entry in fs::read_dir(&parent).context("cannot scan live directories")? {
                let entry = entry.context("cannot read live directory")?;
                if entry
                    .file_type()
                    .context("cannot inspect live directory")?
                    .is_dir()
                {
                    if parent == directory && excluded(tool, entry.file_name().as_encoded_bytes()) {
                        continue;
                    }
                    let watched = watch(&entry.path())?;
                    if credential_dir.as_ref() == Some(&entry.path()) {
                        credential_parent = Some(watched);
                    }
                    pending.push(entry.path());
                }
            }
        }
        Ok(Self {
            descriptor,
            launchers,
            database: tool
                .persistence()
                .credential
                .filter(|_| tool == Tool::Opencode)
                .map(|file| root.join(file)),
            identity: tool
                .persistence()
                .credential
                .filter(|_| tool == Tool::Opencode)
                .and_then(|file| {
                    crate::credentials::opencode_identity(&root.join(file), false).ok()
                }),
            credential_parent,
            home,
            state,
        })
    }

    fn changes(
        &mut self,
        tool: Tool,
        pending: &mut Pending,
        now: Instant,
        profile: SaveProfile,
    ) -> Result<bool> {
        let mut buffer = [MaybeUninit::uninit(); 8192];
        let mut reader = inotify::Reader::new(&self.descriptor, &mut buffer);
        let mut dirty = false;
        let mut credential_event = false;
        let mut urgent = false;
        let mut rebuild = false;
        for _ in 0..512 {
            let event = match reader.next() {
                Ok(event) => event,
                Err(rustix::io::Errno::AGAIN) => break,
                Err(error) => {
                    return Err(ManagerError::Io {
                        context: "cannot read filesystem monitor",
                        source: error.into(),
                    });
                }
            };
            let name = event.file_name().map_or(&[][..], |name| name.to_bytes());
            if event.wd() == self.launchers
                && name != tool.name().as_bytes()
                && name != tool.selection_name().as_bytes()
                && !name.is_empty()
            {
                continue;
            }
            if event.wd() == self.home
                && name
                    != tool
                        .persistence()
                        .state
                        .split('/')
                        .next()
                        .unwrap_or_default()
                        .as_bytes()
                && !tool
                    .persistence()
                    .extra_files
                    .iter()
                    .any(|file| file.as_bytes() == name)
            {
                continue;
            }
            if event.wd() == self.state && excluded(tool, name) {
                continue;
            }
            if tool.persistence().sqlite && sqlite_bookkeeping(name, event.events()) {
                continue;
            }
            urgent |= event.wd() == self.launchers;
            credential_event |= Some(event.wd()) == self.credential_parent
                && tool
                    .persistence()
                    .credential
                    .and_then(|file| file.rsplit('/').next())
                    .is_some_and(|file| {
                        file.as_bytes() == name
                            || (tool == Tool::Opencode && name == b"opencode.db-wal")
                    });
            dirty = true;
            rebuild |= event.events().intersects(
                ReadFlags::ISDIR
                    | ReadFlags::IGNORED
                    | ReadFlags::MOVE_SELF
                    | ReadFlags::QUEUE_OVERFLOW,
            );
            if reader.is_buffer_empty() {
                break;
            }
        }
        if dirty || !reader.is_buffer_empty() {
            pending.change(now, profile, false);
            if credential_event {
                if let Some(path) = &self.database {
                    let current = crate::credentials::opencode_identity(path, false).ok();
                    urgent |= current != self.identity;
                    self.identity = current;
                } else {
                    urgent = true;
                }
            }
            if urgent {
                pending.expedited = Some(now);
            }
        }
        Ok(rebuild || !reader.is_buffer_empty())
    }
}

// Online SQLite reads can update the shared index and close a writable WAL without writing it.
fn sqlite_bookkeeping(name: &[u8], flags: ReadFlags) -> bool {
    !flags.intersects(ReadFlags::ISDIR | ReadFlags::QUEUE_OVERFLOW)
        && (name.ends_with(b"-shm") || (name.ends_with(b"-wal") && flags == ReadFlags::CLOSE_WRITE))
}

fn excluded(tool: Tool, name: &[u8]) -> bool {
    tool.persistence()
        .exclusions
        .iter()
        .any(|item| item.trim_matches('/').as_bytes() == name)
}

#[derive(Default)]
struct Agent {
    watches: Option<Watches>,
    pending: Pending,
    retry: Option<Instant>,
    attempts: usize,
    save_job: Option<String>,
    retry_save: Option<Instant>,
    failures: usize,
    retry_watch: Option<Instant>,
}
impl Agent {
    fn tick(
        &mut self,
        environment: &Environment,
        tool: Tool,
        profile: SaveProfile,
        now: Instant,
    ) -> Result<()> {
        if !environment.path(tool.marker()).is_file() {
            self.watches = None;
            if self.retry.is_some_and(|when| now < when) || jobs::active(environment, tool)? {
                return Ok(());
            }
            if let Some(job) = jobs::latest(environment, tool)?
                && job.operation == Operation::Restore
                && matches!(
                    job.error_code.as_deref(),
                    Some(
                        "needs_attention"
                            | "invalid_settings"
                            | "invalid_data"
                            | "invalid_generation"
                            | "missing_generation"
                    )
                )
            {
                return Ok(());
            }
            let delay = [5, 15, 30, 60, 120]
                .get(self.attempts)
                .copied()
                .unwrap_or(300);
            if self.attempts == 0
                && jobs::latest(environment, tool)?
                    .is_some_and(|job| job.operation == Operation::Restore)
            {
                self.attempts = 1;
                self.retry = Some(now + Duration::from_secs(delay));
                return Ok(());
            }
            self.attempts += 1;
            self.retry = Some(now + Duration::from_secs(delay));
            jobs::scheduled(environment, tool, Operation::Restore)?;
            return Ok(());
        }
        self.retry = None;
        self.attempts = 0;
        if let Some(watches) = &mut self.watches {
            match watches.changes(tool, &mut self.pending, now, profile) {
                Ok(false) => {}
                Ok(true) => self.watches = None,
                Err(error) => {
                    self.watches = None;
                    return Err(error);
                }
            }
        }
        if let Some(identifier) = &self.save_job {
            let job = match jobs::read_job(environment, identifier) {
                Ok(job) => job,
                Err(error) => {
                    self.save_job = None;
                    self.pending.change(now, profile, false);
                    return Err(error);
                }
            };
            match job.state {
                JobState::Succeeded => {
                    self.save_job = None;
                    self.failures = 0;
                }
                JobState::Failed | JobState::Cancelled => {
                    self.save_job = None;
                    self.pending.change(now, profile, false);
                    self.pending.expedited = Some(now);
                    let delay = [5, 15, 30, 60, 120]
                        .get(self.failures)
                        .copied()
                        .unwrap_or(300);
                    self.failures += 1;
                    self.retry_save = Some(now + Duration::from_secs(delay));
                }
                _ => {}
            }
        }
        if self.save_job.is_none()
            && self.pending.due(now)
            && self.retry_save.is_none_or(|when| now >= when)
            && !jobs::active(environment, tool)?
        {
            let receipt = jobs::scheduled(environment, tool, Operation::Backup)?;
            self.save_job = receipt["job_identifier"].as_str().map(str::to_owned);
            self.pending = Pending::default();
            self.retry_save = None;
        }
        if self.watches.is_none() && self.retry_watch.is_none_or(|when| now >= when) {
            self.retry_watch = Some(now + Duration::from_secs(30));
            self.watches = Some(Watches::open(environment, tool)?);
            self.retry_watch = None;
        }
        Ok(())
    }
}

pub(crate) fn run(environment: &Environment) -> Result<Value> {
    let directory = environment.path(DIRECTORY);
    private_directory(&directory)?;
    let _lock = jobs::lock_file(&directory.join("monitor.lock"))?;
    if stopped(environment) {
        return Ok(json!({"stopped":true}));
    }
    let path = socket(environment);
    if path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.file_type().is_socket())
    {
        fs::remove_file(&path).context("cannot retire stale signal socket")?;
    }
    let receiver = UnixDatagram::bind(&path).context("cannot bind state monitor")?;
    receiver
        .set_nonblocking(true)
        .context("cannot bound monitor reads")?;

    let mut agents = Tool::ALL.map(|tool| (tool, Agent::default()));
    let mut last_health = Value::Null;
    let mut settings = environment.settings()?;
    let mut refresh = Instant::now() + Duration::from_secs(2);
    while !stopped(environment) {
        crate::process::reap()?;
        if Instant::now() >= refresh {
            settings = environment.settings()?;
            if Tool::ALL
                .iter()
                .any(|tool| settings.tool(*tool).skillshare.is_some())
            {
                let _ = crate::skillshare::watchdog(environment);
            }
            if settings.herdr_enabled {
                let _ = crate::herdr::watchdog(environment);
            }
            let warning = environment.path("/run/ai-cli-manager/recovery-error");
            match crate::sessions::recovery::tick(environment) {
                Err(error) if error.code() != "busy" => {
                    crate::environment::write_bytes(&warning, error.code().as_bytes())?
                }
                Ok(()) if warning.exists() => {
                    fs::remove_file(warning).context("cannot clear recovery error")?
                }
                _ => {}
            }
            refresh = Instant::now() + Duration::from_secs(2);
        }
        let now = Instant::now();
        let mut health = json!({});
        for _ in 0..64 {
            let mut message = [0; 16];
            let size = match receiver.recv(&mut message) {
                Ok(size) => size,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(source) => {
                    return Err(ManagerError::Io {
                        context: "cannot receive hook signal",
                        source,
                    });
                }
            };
            for (tool, agent) in &mut agents {
                if tool.name().as_bytes() == &message[..size] && settings.tool(*tool).enabled {
                    agent.pending.change(
                        now,
                        settings
                            .tool(*tool)
                            .save_profile
                            .unwrap_or(settings.save_profile),
                        true,
                    );
                    fs::write(directory.join(format!("{}.seen", tool.name())), [])
                        .context("cannot record hook receipt")?;
                }
            }
        }
        for (tool, agent) in &mut agents {
            let selected = settings.tool(*tool);
            if !selected.enabled || !selected.initialized {
                *agent = Agent::default();
                continue;
            }
            let result = agent.tick(
                environment,
                *tool,
                selected.save_profile.unwrap_or(settings.save_profile),
                now,
            );
            health[tool.name()] = json!({"watching":agent.watches.is_some(),"pending":agent.pending.first.is_some() || agent.save_job.is_some(),"error":result.err().map(|error|error.code()).or_else(||agent.retry_watch.map(|_|"watch_retry"))});
        }
        if stopped(environment) || health == json!({}) {
            break;
        }
        if health != last_health {
            write_json(&directory.join("monitor.json"), &health)?;
            last_health = health;
        }
        thread::sleep(Duration::from_millis(200));
    }
    if directory.is_dir() {
        fs::remove_file(path).context("cannot close monitor socket")?;
    }
    Ok(json!({"stopped":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sqlite_reads_do_not_reschedule_saves_but_real_changes_do() {
        for flag in [ReadFlags::MODIFY, ReadFlags::CLOSE_WRITE] {
            assert!(sqlite_bookkeeping(b"state.sqlite-shm", flag));
        }
        assert!(sqlite_bookkeeping(
            b"state.sqlite-wal",
            ReadFlags::CLOSE_WRITE
        ));
        for flag in [
            ReadFlags::MODIFY,
            ReadFlags::CREATE,
            ReadFlags::DELETE,
            ReadFlags::MOVED_TO,
        ] {
            assert!(!sqlite_bookkeeping(b"state.sqlite-wal", flag));
        }
        assert!(!sqlite_bookkeeping(
            b"state.sqlite-shm",
            ReadFlags::QUEUE_OVERFLOW
        ));
        assert!(!sqlite_bookkeeping(
            b"state.sqlite-shm",
            ReadFlags::ISDIR | ReadFlags::DELETE
        ));
        assert!(!sqlite_bookkeeping(
            b"history.jsonl",
            ReadFlags::CLOSE_WRITE
        ));
    }

    #[test]
    fn continuous_activity_and_duplicate_hooks_cannot_postpone_saves_forever() {
        let start = Instant::now();
        let mut pending = Pending::default();
        for seconds in 0..300 {
            let now = start + Duration::from_secs(seconds);
            pending.change(now, SaveProfile::Balanced, false);
            assert!(!pending.due(now));
        }
        assert!(pending.due(start + Duration::from_secs(300)));
        let mut pending = Pending::default();
        pending.change(start, SaveProfile::Balanced, true);
        pending.change(start + Duration::from_secs(4), SaveProfile::Balanced, true);
        assert!(!pending.due(start + Duration::from_secs(4)));
        assert!(pending.due(start + Duration::from_secs(5)));
    }
}
