use crate::{
    configuration::read_optional,
    domain::{Context, Result, Tool},
    environment::{Environment, write_bytes},
    process,
};
use std::{
    ffi::OsString,
    time::{Duration, Instant},
};

pub(crate) fn reconcile_cron(environment: &Environment) -> Result<()> {
    let _cron = crate::jobs::lock_file(&environment.path("/run/ai-cli-manager/cron.lock"))?;
    let settings = environment.settings()?;
    let mut cron = String::from("# ai-cli-manager: generated from manager settings\n");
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
        if selected.automatic_updates {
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
        process::run_checked(
            environment,
            "update_cron",
            &Vec::<OsString>::new(),
            Instant::now() + Duration::from_secs(5),
        )?;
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
            "AI CLI Manager".into(),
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

fn wait_idle(environment: &Environment, deadline: Instant) -> Result<bool> {
    loop {
        let mut active = false;
        for tool in Tool::ALL {
            active |= crate::jobs::active(environment, tool)?;
        }
        if !active {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(5));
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
    let result = drain(
        environment,
        Duration::from_millis(milliseconds),
        reason == StopReason::Uninstall,
    );
    if reason != StopReason::Array
        && let Err(error) = &result
        && error.code() != "descendants_alive"
    {
        resume_locked(environment)?;
    }
    result
}

fn drain(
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
    let mut errors = Vec::new();
    let admission_deadline = started + budget / 6;
    loop {
        match jobs::lock_file(&environment.path("/run/ai-cli-manager/admission.lock")) {
            Ok(_lock) => break,
            Err(ManagerError::Rejected("busy", _)) if Instant::now() < admission_deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(error) => {
                errors.push(json!({"admission":crate::domain::SafeFailure::from(&error)}));
                break;
            }
        }
    }
    for tool in Tool::ALL {
        if let Err(error) = jobs::cancel(environment, tool) {
            errors.push(json!({"tool":tool,"cancel":crate::domain::SafeFailure::from(&error)}));
        }
    }
    if let Err(error) = crate::monitor::wait_stopped(environment, admission_deadline) {
        errors.push(json!({"monitor":crate::domain::SafeFailure::from(&error)}));
    }
    let backup_deadline = started + budget * 5 / 6;
    if !wait_idle(environment, backup_deadline)? {
        if !wait_idle(environment, deadline)? {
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
            if settings.tool(tool).enabled && settings.tool(tool).initialized {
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
    if !wait_idle(environment, backup_deadline)? {
        for tool in Tool::ALL {
            jobs::cancel(environment, tool)?;
        }
        if !wait_idle(environment, deadline)? {
            return Err(ManagerError::Rejected(
                "descendants_alive",
                "final backup workers have not drained within the shutdown budget",
            ));
        }
    }
    for (tool, receipt) in reports {
        match receipt {
            Err(error) => {
                errors.push(json!({"tool":tool,"error":crate::domain::SafeFailure::from(&error)}))
            }
            Ok(_) => {
                if let Some(record) = jobs::latest(environment, tool)?
                    && record.state != JobState::Succeeded
                {
                    errors.push(
                        json!({"tool":tool,"code":record.error_code,"error":record.error_message}),
                    );
                }
            }
        }
    }
    crate::monitor::wait_stopped(environment, deadline)?;
    process::finish_children(deadline)?;
    if !errors.is_empty() {
        crate::environment::write_json(
            &environment.path("/run/ai-cli-manager/shutdown-errors.json"),
            &errors,
        )?;
        return Err(ManagerError::Rejected(
            "final_backup_failed",
            "workers drained but one or more final backups failed; inspect shutdown status",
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
        let _cron = jobs::lock_file(&environment.path("/run/ai-cli-manager/cron.lock"))?;
        let schedule = environment.path("/boot/config/plugins/ai-cli-manager/schedule.cron");
        let previous = read_optional(&schedule)?.unwrap_or_default();
        let result = (|| {
            crate::configuration::apply_policy(environment, &changes)?;
            write_bytes(&schedule, b"# ai-cli-manager uninstalled\n")?;
            process::run_checked(environment, "update_cron", &[], deadline)?;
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
