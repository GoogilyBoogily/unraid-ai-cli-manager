mod package;
mod service;
mod state;

use crate::{
    configuration,
    domain::{Context, ManagerError, Result, SafeFailure, Tool, ToolSelection},
    environment::{self, Environment, private_directory, write_json},
    generations::{StorageLease, timestamp},
    jobs, process, storage, tools,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) const STORE: &str = "/mnt/user/appdata/herdr-core";
const VERSION: &str = "0.1.23";
const RUN: &str = "/run/ai-cli-manager/herdr";
const BUSY: ManagerError = ManagerError::Rejected(
    "herdr_busy",
    "finish managed Core terminals before continuing",
);
const STOPPING: ManagerError = ManagerError::Rejected("stopping", "Core admission closed");
const TIMEOUT: ManagerError = ManagerError::Rejected(
    "deadline_exceeded",
    "Core did not stop before the final save window",
);
const CONFLICT: ManagerError = ManagerError::Rejected(
    "herdr_conflict",
    "review the existing Core process, endpoint or launcher",
);
const WAIT: ManagerError = ManagerError::Rejected(
    "waiting_for_agents",
    "waiting for enabled agents to restore",
);
const LINK: &str = "/root/.local/bin/herdr-core";

#[derive(Debug, Clone, Copy, PartialEq, clap::ValueEnum)]
pub(crate) enum Action {
    Enable,
    Disable,
    Start,
}

fn settings(env: &Environment, enabled: bool) -> Result<()> {
    let _lock = jobs::lock_file(&env.path("/run/ai-cli-manager/settings.lock"))?;
    let path = env.path("/boot/config/plugins/ai-cli-manager/settings.json");
    let before = env.settings()?;
    let mut next = before.clone();
    next.herdr_enabled = enabled;
    // Older dashboards accepted grants even before Core was installed. An
    // explicit enable must never turn those stale grants into root launches.
    // Ordinary startup and array cycling leave the saved grants alone.
    for tool in Tool::ALL {
        next.tool_mut(tool).allow_root_recovery = false;
    }
    next.validate()?;
    write_json(&path, &next)?;
    if let Err(e) = crate::unraid::reconcile_cron(env) {
        write_json(&path, &before)?;
        return Err(e.after_rollback(crate::unraid::reconcile_cron(env)));
    }
    Ok(())
}

fn ready(env: &Environment) -> Result<()> {
    if !storage::available(env, STORE)? {
        return Err(ManagerError::Rejected(
            "waiting_for_storage",
            "Core needs mounted user shares",
        ));
    }
    let report = crate::operations::status(env, ToolSelection::All)?;
    for tool in Tool::ALL {
        let agent = &report["tools"][tool.name()];
        if env.settings()?.tool(tool).enabled
            && (agent["operational"] != true
                || agent["conversation_recovery"] != "state_ready"
                || agent["accepting_sessions"] != true)
        {
            return Err(WAIT);
        }
    }
    Ok(())
}

fn control(env: &Environment) -> PathBuf {
    env.path(RUN)
}
fn record(env: &Environment, action: Action, error: Option<&ManagerError>) -> Result<()> {
    write_json(
        &control(env).join("last.json"),
        &json!({"action":format!("{action:?}"),"time":timestamp()?,"error":error.map(SafeFailure::from)}),
    )
}

fn launch(env: &Environment, action: Action) -> Result<()> {
    let base = control(env);
    if action == Action::Disable {
        require_idle(env)?;
        service::stop(env, Instant::now() + Duration::from_secs(10))?;
        settings(env, false)?;
        return service::unlink(env);
    }
    if action == Action::Start && !env.settings()?.herdr_enabled {
        return Err(STOPPING);
    }
    if env.stopping() {
        return Err(STOPPING);
    }
    if service::running(env)?.is_some() {
        return Ok(());
    }
    ready(env)?;
    service::check_link(env)?;
    for tool in Tool::ALL {
        storage::check_overlap(STORE, env.settings()?.storage_path(tool))?;
    }
    let online = action == Action::Enable;
    if tools::entry_exists(&base.join("server.json"))? {
        return Err(CONFLICT);
    }
    let create = online && !tools::entry_exists(&env.path(STORE))?;
    let lease = StorageLease::open(env, STORE, create, create)?;
    let root = lease.root();
    if online && !tools::entry_exists(&root.join("state.json"))? {
        for entry in fs::read_dir(&root).context("cannot inspect Core storage")? {
            if entry.context("cannot inspect Core files")?.file_name() != package::CACHE {
                return Err(CONFLICT);
            }
        }
    }
    package::install(env, &lease, online)?;
    state::restore(&base, &root, online)?;
    ready(env)?;
    // Cron refresh drains subprocesses, so finish it before spawning Core.
    let enabling = online && !env.settings()?.herdr_enabled;
    if enabling {
        settings(env, true)?;
    }
    let result = activate(env, &base, &root);
    if enabling && let Err(error) = result {
        return Err(error.after_rollback(settings(env, false)));
    }
    result
}

fn activate(env: &Environment, base: &Path, root: &Path) -> Result<()> {
    let admission = jobs::lock_file(&env.path("/run/ai-cli-manager/admission.lock"))?;
    if env.stopping() {
        return Err(STOPPING);
    }
    let mut child = service::start(env)?;
    drop(admission);
    let result = (|| {
        service::wait_ready(env, &mut child)?;
        state::save(&base.join("live"), root)?;
        if env.stopping() {
            return Err(STOPPING);
        }
        service::link(env)?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = service::unlink(env);
        let cleanup = service::stop_process(env, Instant::now() + Duration::from_secs(4));
        if child
            .try_wait()
            .context("cannot inspect Core startup")?
            .is_none()
        {
            child.kill().context("cannot cancel Core startup")?;
            child.wait().context("cannot reap Core startup")?;
        }
        let cleanup = cleanup.and_then(|()| {
            fs::remove_file(base.join("server.json")).context("cannot retire failed Core")
        });
        return Err(error.after_rollback(cleanup));
    }
    Ok(())
}

pub(crate) fn worker(env: &Environment, action: Action) -> Result<Value> {
    let base = control(env);
    private_directory(&base)?;
    let _lock = jobs::lock_file(&base.join("service.lock"))?;
    if env.stopping() {
        return Err(STOPPING);
    }
    let result = launch(env, action);
    record(env, action, result.as_ref().err())?;
    result.map(|_| json!({"done":true}))
}

pub(crate) fn enqueue(env: &Environment, action: Action) -> Result<Value> {
    let _admission = jobs::lock_file(&env.path("/run/ai-cli-manager/admission.lock"))?;
    if env.stopping() {
        return Err(STOPPING);
    }
    let base = control(env);
    private_directory(&base)?;
    if busy(env)? {
        return Err(BUSY);
    }
    let command = match action {
        Action::Enable => "enable",
        Action::Disable => "disable",
        Action::Start => "start",
    };
    let mut child = Command::new(std::env::current_exe().context("cannot locate manager")?)
        .args(["__internal", "herdr-worker", command])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot enqueue Core worker")?;
    let id = process::identity(child.id());
    if let Ok(ref id) = id {
        write_json(&base.join("worker.json"), id)?;
    } else {
        drop(_admission);
        if !child.wait().context("cannot reap Core worker")?.success() {
            return Err(CONFLICT);
        }
    }
    Ok(json!({"enqueued":true}))
}

fn busy(env: &Environment) -> Result<bool> {
    let Some(bytes) = configuration::read_optional(&control(env).join("worker.json"))? else {
        return Ok(false);
    };
    process::alive(&serde_json::from_slice(&bytes)?)
}

pub(crate) fn watchdog(env: &Environment) -> Result<()> {
    if env.stopping()
        || !env.settings()?.herdr_enabled
        || busy(env)?
        || tools::entry_exists(&control(env).join("server.json"))?
        || !storage::available(env, STORE)?
    {
        return Ok(());
    }
    if let Some(bytes) = configuration::read_optional(&control(env).join("last.json"))? {
        let report: Value = serde_json::from_slice(&bytes)?;
        if timestamp()?.saturating_sub(report["time"].as_u64().unwrap_or(0)) < 10 {
            return Ok(());
        }
    }
    enqueue(env, Action::Start).map(|_| ())
}

pub(crate) fn require_ready(env: &Environment, enabled: bool) -> Result<()> {
    if !enabled || status(env, enabled)["ready"] != true {
        return Err(ManagerError::Rejected(
            "herdr_not_ready",
            "start Herdr Core before managing session recovery",
        ));
    }
    Ok(())
}

pub(crate) fn status(env: &Environment, enabled: bool) -> Value {
    let mut report = json!({"enabled":enabled,"version":VERSION,"ready":false,"busy":false,"tailscale_interface":env.path("/sys/class/net/tailscale0").is_dir()});
    let result = (|| -> Result<()> {
        report["busy"] = json!(busy(env)?);
        if let Some(bytes) = configuration::read_optional(&control(env).join("last.json"))? {
            let last: Value = serde_json::from_slice(&bytes)?;
            if let Some(code) = last["error"]["code"]
                .as_str()
                .filter(|v| v.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'))
            {
                report["error"] = json!(code)
            }
        }
        if enabled {
            report["storage"] = json!(storage::available(env, STORE)?);
            if let Some(id) = service::running(env)? {
                report["ready"] = json!(
                    report["busy"] == false
                        && !env.stopping()
                        && report["storage"] == true
                        && service::endpoint(env, &id).is_ok()
                );
            } else if tools::entry_exists(&control(env).join("server.json"))? {
                return Err(CONFLICT);
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        report["error"] = json!(e.code())
    }
    report
}

pub(crate) fn shutdown(env: &Environment, deadline: Instant) -> Result<()> {
    let base = control(env);
    if !base.exists() {
        return Ok(());
    }
    loop {
        match jobs::lock_file(&base.join("service.lock")) {
            Ok(_lock) => return service::stop(env, deadline),
            Err(ManagerError::Rejected("busy", _)) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(15))
            }
            Err(e) => return Err(e),
        }
    }
}

pub(crate) use service::{call, connect, require_idle, running};
pub(crate) fn service_lock(env: &Environment) -> Result<fs::File> {
    jobs::lock_file(&control(env).join("service.lock"))
}
