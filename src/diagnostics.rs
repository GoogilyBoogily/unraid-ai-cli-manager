use crate::{
    configuration::read_optional,
    domain::{AttemptOutcome, Context, JobState, ManagerError, Operation, Result, Tool},
    environment::{Environment, write_json},
    generations::{StorageLease, timestamp},
    jobs::JobRecord,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    #[serde(default)]
    minimum_severity: Severity,
    #[serde(default = "default_cooldown")]
    cooldown_minutes: u16,
    #[serde(default)]
    session_summaries: bool,
    saves: bool,
    updates: bool,
    initialization: bool,
    recovery: bool,
    persistent: bool,
    size_kib: u32,
    files: u8,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Severity {
    #[default]
    Normal,
    Warning,
    Alert,
}
impl Severity {
    fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Warning => "warning",
            Self::Alert => "alert",
        }
    }
}
fn default_cooldown() -> u16 {
    60
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            minimum_severity: Severity::Normal,
            cooldown_minutes: default_cooldown(),
            session_summaries: false,
            saves: true,
            updates: true,
            initialization: true,
            recovery: false,
            persistent: false,
            size_kib: 256,
            files: 3,
        }
    }
}
impl Preferences {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.cooldown_minutes > 1440
            || !(16..=4096).contains(&self.size_kib)
            || !(1..=10).contains(&self.files)
        {
            return Err(ManagerError::Rejected(
                "invalid_settings",
                "use 0–1440 cooldown minutes, 16–4096 KiB and 1–10 diagnostic files",
            ));
        }
        Ok(())
    }
}

fn category(operation: &Operation) -> &'static str {
    match operation {
        Operation::Backup => "save",
        Operation::Initialize => "initialize",
        Operation::Restore => "restore",
        Operation::Usage => "usage",
        Operation::Cleanup { .. } => "cleanup",
        Operation::Storage { .. } => "storage",
        Operation::Install
        | Operation::Update
        | Operation::ScheduledUpdate
        | Operation::Rollback { .. }
        | Operation::AcceptVersion { .. }
        | Operation::RestoreVersion { .. } => "update",
        #[cfg(feature = "test-support")]
        Operation::Probe => "probe",
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Event {
    time: u64,
    tool: Tool,
    operation: String,
    state: JobState,
    installation: AttemptOutcome,
    persistence: AttemptOutcome,
    code: Option<String>,
    diagnostic_error: Option<String>,
}
fn event(record: &JobRecord) -> Result<Event> {
    Ok(Event {
        time: timestamp()?,
        tool: record.tool,
        operation: category(&record.operation).to_owned(),
        state: record.state,
        installation: record.installation,
        persistence: record.persistence,
        code: record.error_code.clone(),
        diagnostic_error: record.diagnostic_error.clone(),
    })
}

fn rotate(root: &Path, entry: &Event, size_kib: u32, files: u8) -> Result<()> {
    let file = |index: u8| root.join(format!("ai-cli-manager-events-{index}.jsonl"));
    let limit = u64::from(size_kib) * 1024;
    let mut line = serde_json::to_vec(entry)?;
    line.push(b'\n');
    let length = |index| match fs::symlink_metadata(file(index)) {
        Ok(metadata)
            if metadata.is_file()
                && metadata.nlink() == 1
                && metadata.mode() & 0o077 == 0
                && metadata.uid() == rustix::process::geteuid().as_raw() =>
        {
            Ok(Some(metadata.len()))
        }
        Ok(_) => Err(ManagerError::Rejected(
            "unsafe_path",
            "expected a regular diagnostic file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ManagerError::Io {
            context: "cannot inspect diagnostic log",
            source,
        }),
    };
    for index in 0..10 {
        if length(index)?.is_some_and(|size| index >= files || size > limit) {
            fs::remove_file(file(index)).context("cannot expire diagnostic log")?;
        }
    }
    if length(0)?.unwrap_or(0) + line.len() as u64 > limit {
        if files == 1 {
            fs::remove_file(file(0)).context("cannot expire diagnostic log")?;
        }
        for index in (1..files).rev() {
            if length(index - 1)?.is_some() {
                fs::rename(file(index - 1), file(index)).context("cannot rotate diagnostic log")?;
            }
        }
    }
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(file(0))
        .context("cannot open diagnostic log")?;

    if log
        .metadata()
        .context("cannot inspect diagnostic log")?
        .nlink()
        != 1
    {
        return Err(ManagerError::Rejected(
            "unsafe_path",
            "diagnostic log must be private",
        ));
    }
    log.write_all(&line).context("cannot append diagnostic log")
}

pub(crate) fn persist(environment: &Environment, record: &JobRecord) -> Result<()> {
    let settings = environment.settings()?;
    let preferences = &settings.diagnostics;
    if preferences.persistent
        && settings.tool(record.tool).initialized
        && crate::storage::available(environment, settings.storage_path(record.tool))?
    {
        let lease = StorageLease::acquire(environment, record.tool, false)?;
        rotate(
            &lease.root(),
            &event(record)?,
            preferences.size_kib,
            preferences.files,
        )?;
    }
    Ok(())
}

pub(crate) fn recent(environment: &Environment, tool: Tool) -> Result<Vec<Event>> {
    let path = environment.path(format!("/run/ai-cli-manager/events-{}.json", tool.name()));
    let events: Vec<Event> = read_optional(&path)?
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()?
        .unwrap_or_default();
    if events.len() > 32
        || events.iter().any(|event| {
            event.tool != tool
                || [&event.operation]
                    .into_iter()
                    .chain(event.code.iter())
                    .chain(event.diagnostic_error.iter())
                    .any(|code| {
                        code.len() > 64
                            || !code
                                .bytes()
                                .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                    })
        })
    {
        return Err(ManagerError::Rejected(
            "invalid_data",
            "invalid diagnostic event",
        ));
    }
    Ok(events)
}

pub(crate) fn finish(environment: &Environment, record: &mut JobRecord) {
    if let Err(error) = notify_job(environment, record) {
        record.diagnostic_error = Some(error.code().to_owned());
    }
    if let Err(error) = remember(environment, record) {
        record.diagnostic_error = Some(error.code().to_owned());
    }
}

fn remember(environment: &Environment, record: &JobRecord) -> Result<()> {
    let mut events = match recent(environment, record.tool) {
        Ok(events) => events,
        Err(ManagerError::Json(_) | ManagerError::Rejected("invalid_data", _)) => Vec::new(),
        Err(error) => return Err(error),
    };
    events.insert(0, event(record)?);
    events.truncate(32);
    write_json(
        &environment.path(format!(
            "/run/ai-cli-manager/events-{}.json",
            record.tool.name()
        )),
        &events,
    )
}
fn notify_job(environment: &Environment, record: &JobRecord) -> Result<()> {
    if record.state == JobState::Cancelled || record.expected_refusal() {
        return Ok(());
    }
    let preferences = environment.settings()?.diagnostics;
    let kind = category(&record.operation);
    let enabled = match kind {
        "save" | "storage" => preferences.saves,
        "update" => preferences.updates,
        "initialize" | "restore" => preferences.initialization,
        _ => return Ok(()),
    };
    if record.result.as_ref().is_some_and(|outcome| {
        outcome.details["deferred"] == true || outcome.details.get("skipped").is_some()
    }) {
        return Ok(());
    }
    let failure = if record.state == JobState::Failed {
        Some(record.error_code.as_deref().unwrap_or("job_failed"))
    } else if record
        .result
        .as_ref()
        .is_some_and(|outcome| !outcome.details["live_package_error"].is_null())
    {
        Some("cached_package_used")
    } else {
        None
    };
    let severity =
        if record.persistence == AttemptOutcome::Failed || matches!(kind, "save" | "restore") {
            Severity::Alert
        } else {
            Severity::Warning
        };
    notification(
        environment,
        record.tool,
        kind,
        enabled,
        severity,
        failure,
        &preferences,
    )
}

pub(crate) fn skillshare(env: &Environment, tool: Tool, error: Option<&str>) -> Result<()> {
    let prefs = env.settings()?.diagnostics;
    notification(
        env,
        tool,
        "skillshare",
        prefs.updates,
        Severity::Warning,
        error,
        &prefs,
    )
}

fn notification(
    environment: &Environment,
    tool: Tool,
    kind: &str,
    enabled: bool,
    severity: Severity,
    failure: Option<&str>,
    preferences: &Preferences,
) -> Result<()> {
    let marker = environment.path(format!(
        "/run/ai-cli-manager/notification-{}-{kind}.json",
        tool.name()
    ));
    let previous: Value = read_optional(&marker)?
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()?
        .unwrap_or_default();
    let recovered = failure.is_none();
    if recovered && previous["failure"].is_null() {
        return Ok(());
    }
    let now = timestamp()?;
    let severity = if recovered {
        Severity::Normal
    } else {
        severity
    };
    let deliver = enabled
        && severity >= preferences.minimum_severity
        && (!recovered || (preferences.recovery && previous["delivered"] == true));
    if !recovered
        && previous["failure"] == json!(failure)
        && previous["delivered"] == true
        && (preferences.cooldown_minutes == 0
            || now.saturating_sub(previous["time"].as_u64().unwrap_or_default())
                < u64::from(preferences.cooldown_minutes) * 60)
    {
        return Ok(());
    }
    let result = if deliver {
        let subject = if recovered {
            "AI Agent Manager recovered"
        } else {
            "AI Agent Manager needs attention"
        };
        let description = format!(
            "{} {kind}: {}. Open Settings > AI Agent Manager for details.",
            tool.name(),
            failure.unwrap_or("recovered")
        );
        crate::unraid::notify(environment, subject, &description, severity.name())
    } else {
        Ok(())
    };
    if recovered {
        result?;
        return write_json(&marker, &json!({"failure":null}));
    }
    write_json(
        &marker,
        &json!({"time":now,"failure":failure,"delivered":deliver && result.is_ok(),"delivery_error":result.as_ref().err().map(ManagerError::code)}),
    )?;
    result
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct RecoverySummary {
    pub resumed: u64,
    pub review: u64,
    last: u64,
}
impl RecoverySummary {
    pub(crate) fn flush(mut self, env: &Environment, prefs: &Preferences, now: u64) -> Result<()> {
        let path = env.path("/run/ai-cli-manager/session-summary.json");
        if !prefs.session_summaries || prefs.minimum_severity == Severity::Alert {
            if path
                .try_exists()
                .context("cannot inspect recovery summary")?
            {
                fs::remove_file(path).context("cannot clear recovery summary")?;
            }
            return Ok(());
        }
        if prefs.minimum_severity == Severity::Warning {
            self.resumed = 0
        }
        let changed = self.review + self.resumed > 0;
        if let Some(bytes) = read_optional(&path)? {
            let old: Self = serde_json::from_slice(&bytes)?;
            self.last = old.last;
            self.review = self.review.saturating_add(old.review);
            if prefs.minimum_severity == Severity::Normal {
                self.resumed = self.resumed.saturating_add(old.resumed);
            }
        }
        if self.review == 0 && self.resumed == 0 {
            return Ok(());
        }
        if now.saturating_sub(self.last) < 60 * u64::from(prefs.cooldown_minutes) {
            if changed {
                write_json(&path, &self)?;
            }
            return Ok(());
        }
        let result = crate::unraid::notify(
            env,
            "Agent session recovery",
            &format!(
                "{} resumed, {} need review. Check Sessions.",
                self.resumed, self.review
            ),
            if self.review > 0 { "warning" } else { "normal" },
        );
        self.last = now;
        if result.is_ok() {
            self.resumed = 0;
            self.review = 0;
        }
        write_json(&path, &self)?;
        result
    }
}
