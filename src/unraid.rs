use crate::{
    configuration::read_optional,
    domain::{Context, Result, Tool},
    environment::{Environment, write_bytes},
    process,
};
use std::time::{Duration, Instant};

fn cron_lock(environment: &Environment, deadline: Instant) -> Result<std::fs::File> {
    let path = environment.path("/run/ai-cli-manager/cron.lock");
    let until = deadline.min(Instant::now() + Duration::from_secs(6));
    loop {
        match crate::jobs::lock_file(&path) {
            Err(error) if error.code() == "busy" && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

fn refresh_cron(environment: &Environment, deadline: Instant) -> Result<()> {
    // Unraid 7.4.1 ships update_cron with a malformed Bash shebang.
    let script = environment.program("update_cron")?;
    process::run_checked(environment, "bash", &[script.into_os_string()], deadline)?;
    Ok(())
}

pub(crate) fn reconcile_cron(environment: &Environment) -> Result<()> {
    let _cron = cron_lock(environment, Instant::now() + Duration::from_secs(6))?;
    let settings = environment.settings()?;
    let mut cron = String::from("# ai-cli-manager: generated from manager settings\n");
    if settings.herdr_enabled {
        cron.push_str(
            "* * * * * /usr/local/sbin/ai-cli-manager __internal watchdog >/dev/null 2>&1\n",
        );
    }
    for tool in Tool::ALL {
        let selected = settings.tool(tool);
        if !selected.initialized
            || !selected.enabled
            || crate::migration::recovery_required(environment, tool)?
        {
            continue;
        }
        if !cron.contains("__internal watchdog") {
            cron.push_str(
                "* * * * * /usr/local/sbin/ai-cli-manager __internal watchdog >/dev/null 2>&1\n",
            );
        }
        let schedule = if settings.backup_interval_minutes == 60 {
            "0 * * * *".to_owned()
        } else {
            format!("*/{} * * * *", settings.backup_interval_minutes)
        };
        cron.push_str(&format!("{schedule} /usr/local/sbin/ai-cli-manager __internal tick --operation backup --tool {} >/dev/null 2>&1\n",tool.name()));
        if selected.automatic_updates && selected.upstream_enabled {
            cron.push_str(&format!("0 4 * * * /usr/local/sbin/ai-cli-manager __internal tick --operation update --tool {} >/dev/null 2>&1\n",tool.name()));
        }
    }
    let path = environment.path("/boot/config/plugins/ai-cli-manager/schedule.cron");
    if read_optional(&path)?.as_deref() != Some(cron.as_bytes()) {
        write_bytes(&path, cron.as_bytes())?;
    }
    if environment
        .path("/var/log/plugins/ai-cli-manager.plg")
        .exists()
    {
        refresh_cron(environment, Instant::now() + Duration::from_secs(5))?;
    }
    Ok(())
}

pub(crate) fn notify(
    environment: &Environment,
    subject: &str,
    description: &str,
    severity: &str,
) -> Result<()> {
    process::run_checked(
        environment,
        "notify",
        &[
            "-e".into(),
            "AI Agent Manager".into(),
            "-s".into(),
            subject.into(),
            "-d".into(),
            description.into(),
            "-i".into(),
            severity.into(),
        ],
        Instant::now() + Duration::from_secs(3),
    )
    .map(|_| ())
}

pub(crate) fn event(environment: &Environment, event: &str) -> Result<serde_json::Value> {
    use crate::{domain::ManagerError, jobs};
    use serde_json::json;
    match event {
        "disks_mounted" => {
            let admission =
                jobs::lock_file(&environment.path("/run/ai-cli-manager/admission.lock"))?;
            write_bytes(
                &environment.path("/run/ai-cli-manager/array-started"),
                b"started",
            )?;
            let stopping = environment.path("/run/ai-cli-manager/stopping");
            if stopping.exists() {
                std::fs::remove_file(stopping).context("cannot reset stop admission")?;
            }
            write_bytes(
                &environment.path("/run/ai-cli-manager/restarts.json"),
                b"[]",
            )?;
            drop(admission);
            enqueue_start()
        }
        "stopping" => {
            write_bytes(
                &environment.path("/run/ai-cli-manager/stopping"),
                b"stopping\n",
            )?;
            Ok(json!({"accepting_jobs":false}))
        }
        _ => Err(ManagerError::Rejected(
            "invalid_event",
            "unsupported Unraid event",
        )),
    }
}

fn enqueue_start() -> Result<serde_json::Value> {
    use serde_json::json;
    use std::os::unix::process::CommandExt;
    std::process::Command::new(std::env::current_exe().context("cannot locate manager")?)
        .args(["__internal", "start"])
        .process_group(0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("cannot enqueue array initialization")?;
    Ok(json!({"enqueued":true}))
}

pub(crate) fn resume(environment: &Environment) -> Result<serde_json::Value> {
    let _shutdown = crate::jobs::lock_file(&environment.path("/run/ai-cli-manager/shutdown.lock"))?;
    resume_locked(environment)
}

fn resume_locked(environment: &Environment) -> Result<serde_json::Value> {
    let marker = environment.path("/run/ai-cli-manager/maintenance");
    if marker
        .try_exists()
        .context("cannot inspect maintenance flag")?
    {
        std::fs::remove_file(marker).context("cannot resume manager")?;
    }
    if environment.stopping() || !environment.storage_available()? {
        return Ok(serde_json::json!({"enqueued":false}));
    }
    enqueue_start()
}

pub(crate) fn start(environment: &Environment) -> Result<serde_json::Value> {
    use crate::{domain::Operation, jobs};
    use serde_json::json;
    if environment.stopping() {
        return Ok(json!({"skipped":"stopping"}));
    }
    let cron = reconcile_cron(environment);

    let settings = environment.settings()?;
    let mut reports = Vec::new();
    for tool in Tool::ALL {
        if settings.tool(tool).enabled && settings.tool(tool).initialized {
            reports.push(
                match jobs::scheduled(environment, tool, Operation::Restore) {
                    Ok(receipt) => json!({"tool":tool,"receipt":receipt}),
                    Err(error) => {
                        json!({"tool":tool,"error":crate::domain::SafeFailure::from(&error)})
                    }
                },
            );
        }
    }
    crate::environment::write_json(
        &environment.path("/run/ai-cli-manager/start.json"),
        &reports,
    )?;
    let monitor = crate::monitor::watchdog(environment);
    crate::environment::write_json(
        &environment.path("/run/ai-cli-manager/start-errors.json"),
        &json!({"cron":cron.as_ref().err().map(crate::domain::SafeFailure::from),
               "monitor":monitor.as_ref().err().map(crate::domain::SafeFailure::from)}),
    )?;
    cron?;
    monitor?;
    Ok(json!({"jobs":reports}))
}

#[derive(Default)]
struct Drain {
    unknown: Vec<Tool>,
    errors: Vec<serde_json::Value>,
}

impl Drain {
    fn cancel(&mut self, environment: &Environment) {
        for tool in Tool::ALL {
            if !self.unknown.contains(&tool)
                && let Err(error) = crate::jobs::cancel(environment, tool)
            {
                self.errors.push(serde_json::json!({"tool":tool,"cancel":crate::domain::SafeFailure::from(&error)}));
            }
        }
    }

    fn wait_idle(&mut self, environment: &Environment, deadline: Instant) -> bool {
        loop {
            let mut active = false;
            for tool in Tool::ALL {
                if self.unknown.contains(&tool) {
                    continue;
                }
                match crate::jobs::active(environment, tool) {
                    Ok(running) => active |= running,
                    Err(error) => {
                        self.unknown.push(tool);
                        self.errors.push(serde_json::json!({"tool":tool,"supervision":crate::domain::SafeFailure::from(&error)}));
                    }
                }
            }
            if !active {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum StopReason {
    Array,
    Upgrade,
    Uninstall,
}

pub(crate) fn shutdown(
    environment: &Environment,
    milliseconds: u64,
    reason: StopReason,
) -> Result<serde_json::Value> {
    use crate::{domain::ManagerError, jobs};
    if !(100..=120_000).contains(&milliseconds) {
        return Err(ManagerError::Rejected(
            "invalid_deadline",
            "shutdown budget must be 100 to 120000 milliseconds",
        ));
    }
    let _shutdown = jobs::lock_file(&environment.path("/run/ai-cli-manager/shutdown.lock"))?;
    if reason == StopReason::Array {
        event(environment, "stopping")?;
    } else {
        write_bytes(
            &environment.path("/run/ai-cli-manager/maintenance"),
            b"maintenance",
        )?;
    }
    if reason != StopReason::Array
        && let Err(error) = crate::herdr::require_idle(environment)
    {
        resume_locked(environment)?;
        return Err(error);
    }
    let mut state = Drain::default();
    let result = drain(
        &mut state,
        environment,
        Duration::from_millis(milliseconds),
        reason == StopReason::Uninstall,
    );
    if let Err(error) = &result {
        state
            .errors
            .push(serde_json::json!({"shutdown":crate::domain::SafeFailure::from(error)}));
        let report = crate::environment::write_json(
            &environment.path("/run/ai-cli-manager/shutdown-errors.json"),
            &state.errors,
        );
        if !state.unknown.is_empty() {
            return Err(ManagerError::Rejected(
                "descendants_alive",
                if report.is_ok() {
                    "cannot confirm worker exit after losing supervision; inspect shutdown errors before resuming"
                } else {
                    "cannot confirm worker exit or save shutdown diagnostics; inspect workers before resuming"
                },
            ));
        }
        report?;
    }
    if reason != StopReason::Array
        && let Err(error) = &result
        && error.code() != "descendants_alive"
    {
        resume_locked(environment)?;
    }
    result
}

fn drain(
    drain: &mut Drain,
    environment: &Environment,
    budget: Duration,
    uninstall: bool,
) -> Result<serde_json::Value> {
    use crate::{
        domain::{JobState, ManagerError},
        jobs,
    };
    use serde_json::json;
    let started = Instant::now();
    let deadline = started + budget;
    // Cumulative deadlines carry spare time forward and reserve 65s for saves.
    let admission_deadline = started + budget / 24;
    loop {
        match jobs::lock_file(&environment.path("/run/ai-cli-manager/admission.lock")) {
            Ok(_lock) => break,
            Err(ManagerError::Rejected("busy", _)) if Instant::now() < admission_deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(error) => {
                drain
                    .errors
                    .push(json!({"admission":crate::domain::SafeFailure::from(&error)}));
                break;
            }
        }
    }
    drain.cancel(environment);
    if let Err(error) = crate::skillshare::shutdown(environment, admission_deadline) {
        drain
            .errors
            .push(json!({"skillshare":crate::domain::SafeFailure::from(&error)}));
    }
    if let Err(error) = crate::monitor::wait_stopped(environment, admission_deadline) {
        drain
            .errors
            .push(json!({"monitor":crate::domain::SafeFailure::from(&error)}));
    }
    if let Err(error) = crate::sessions::recovery::shutdown(
        environment,
        admission_deadline,
        started + budget * 35 / 120,
    ) {
        drain
            .errors
            .push(json!({"recovery":crate::domain::SafeFailure::from(&error)}));
    }
    if let Err(error) = crate::herdr::shutdown(environment, started + budget * 45 / 120) {
        drain
            .errors
            .push(json!({"herdr":crate::domain::SafeFailure::from(&error)}));
    }
    let backup_deadline = started + budget * 110 / 120;
    if !drain.wait_idle(environment, backup_deadline) {
        if !drain.wait_idle(environment, deadline) {
            return Err(ManagerError::Rejected(
                "descendants_alive",
                "manager workers have not drained within the shutdown budget",
            ));
        }
        return Err(ManagerError::Rejected(
            "deadline_exceeded",
            "worker cancellation consumed the final backup window",
        ));
    }
    let settings = environment.settings()?;
    let mut reports = Vec::new();
    if environment.storage_available()? {
        for tool in Tool::ALL {
            if !drain.unknown.contains(&tool)
                && settings.tool(tool).enabled
                && settings.tool(tool).initialized
            {
                let remaining = backup_deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64;
                let receipt = if remaining < 50 {
                    Err(ManagerError::Rejected(
                        "deadline_exceeded",
                        "insufficient time to start the final save",
                    ))
                } else {
                    jobs::final_backup(environment, tool, remaining)
                };
                reports.push((tool, receipt));
            }
        }
    }
    if !drain.wait_idle(environment, backup_deadline) {
        drain.cancel(environment);
        if !drain.wait_idle(environment, deadline) {
            return Err(ManagerError::Rejected(
                "descendants_alive",
                "final backup workers have not drained within the shutdown budget",
            ));
        }
    }
    for (tool, receipt) in reports {
        if drain.unknown.contains(&tool) {
            continue;
        }
        match receipt {
            Err(error) => drain
                .errors
                .push(json!({"tool":tool,"error":crate::domain::SafeFailure::from(&error)})),
            Ok(_) => {
                if let Some(record) = jobs::latest(environment, tool)?
                    && record.state != JobState::Succeeded
                {
                    drain.errors.push(
                        json!({"tool":tool,"code":record.error_code,"error":record.error_message}),
                    );
                }
            }
        }
    }
    crate::monitor::wait_stopped(environment, deadline)?;
    process::finish_children(deadline)?;
    if !drain.errors.is_empty() {
        return Err(ManagerError::Rejected(
            "final_backup_failed",
            "one or more shutdown steps failed; inspect shutdown status",
        ));
    }
    if uninstall {
        let mut locks = Vec::new();
        let mut changes = Vec::new();
        for tool in Tool::ALL {
            if settings.tool(tool).initialized {
                locks.push(jobs::lock_file(&environment.path(tool.lock()))?);
                changes.extend(crate::hooks::removal(environment, tool)?);
            }
        }
        let _cron = cron_lock(environment, deadline)?;
        let schedule = environment.path("/boot/config/plugins/ai-cli-manager/schedule.cron");
        let previous = read_optional(&schedule)?.unwrap_or_default();
        let result = (|| {
            crate::configuration::apply_policy(environment, &changes)?;
            write_bytes(&schedule, b"# ai-cli-manager uninstalled\n")?;
            refresh_cron(environment, deadline)?;
            Ok(())
        })();
        if let Err(error) = result {
            let rollback = crate::configuration::rollback_policy(environment, &changes);
            write_bytes(&schedule, &previous)?;
            rollback?;
            return Err(error);
        }
    }
    Ok(json!({"drained":true,"uninstalled":uninstall}))
}

pub(crate) fn plugin_hook(
    environment: &Environment,
    kind: &str,
    method: &str,
    plugin: &str,
    error: &str,
) -> Result<serde_json::Value> {
    if kind == "plugin"
        && ["install", "update"].contains(&method)
        && plugin == "ai-cli-manager.plg"
        && error.is_empty()
    {
        reconcile_cron(environment)?;
    }
    Ok(
        serde_json::json!({"reconciled":kind=="plugin" && ["install","update"].contains(&method) && plugin=="ai-cli-manager.plg" && error.is_empty()}),
    )
}
