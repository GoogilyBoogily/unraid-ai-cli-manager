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
    saves: bool,
    updates: bool,
    initialization: bool,
    recovery: bool,
    persistent: bool,
    size_kib: u32,
    files: u8,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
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
        if !(16..=4096).contains(&self.size_kib) || !(1..=10).contains(&self.files) {
            return Err(ManagerError::Rejected(
                "invalid_settings",
                "use 16–4096 KiB and 1–10 diagnostic files",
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
    let marker = environment.path(format!(
        "/run/ai-cli-manager/notification-{}-{kind}.json",
        record.tool.name()
    ));
    let previous: Value = read_optional(&marker)?
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()?
        .unwrap_or_default();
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
    let recovered = failure.is_none();
    if recovered && previous["failure"].is_null() {
        return Ok(());
    }
    if !recovered
        && previous["failure"] == json!(failure)
        && (previous["delivered"] == true || !enabled)
    {
        return Ok(());
    }
    let deliver =
        enabled && (!recovered || (preferences.recovery && previous["delivered"] == true));
    let result = if deliver {
        let severity = if recovered {
            "normal"
        } else if record.persistence == AttemptOutcome::Failed
            || kind == "save"
            || kind == "restore"
        {
            "alert"
        } else {
            "warning"
        };
        let subject = if recovered {
            "AI Agent Manager recovered"
        } else {
            "AI Agent Manager needs attention"
        };
        let description = format!(
            "{} {kind}: {}. Open Settings > AI Agent Manager for details.",
            record.tool.name(),
            failure.unwrap_or("recovered")
        );
        crate::unraid::notify(environment, subject, &description, severity)
    } else {
        Ok(())
    };
    if recovered {
        result?;
        return write_json(&marker, &json!({"failure":null}));
    }
    write_json(
        &marker,
        &json!({"failure":failure,"delivered":deliver && result.is_ok(),"delivery_error":result.as_ref().err().map(ManagerError::code)}),
    )?;
    result
}
