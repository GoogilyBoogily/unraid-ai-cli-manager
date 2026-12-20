mod files;
mod package;
mod sync;

use crate::{
    domain::{Context, ManagerError, Result, Tool},
    environment::{self, Environment},
    generations::{StorageLease, timestamp},
    jobs, process, storage, tools,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) const STORE: &str = "/mnt/user/appdata/ai-cli-manager-skillshare";
const RUN: &str = "/run/ai-cli-manager/skillshare";
const INVALID: ManagerError = ManagerError::Rejected(
    "skillshare_invalid",
    "check Skillshare files, ownership and limits",
);
const UNTRUSTED: ManagerError = ManagerError::Rejected(
    "skillshare_trust",
    "review source path, identity and permissions before trusting",
);
const STOP: ManagerError = ManagerError::Rejected("stopping", "Skillshare is stopping");
const CONFLICT: ManagerError =
    ManagerError::Rejected("skillshare_conflict", "review local changes in Skillshare");
type Files = BTreeMap<String, String>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trust {
    path: String,
    identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
    strict: bool,
    #[serde(default)]
    manual: bool,
}
impl Trust {
    pub(crate) fn validate(&self, settings: &crate::domain::Settings, tool: Tool) -> Result<()> {
        storage::validate_path(&self.path)?;
        if !files::valid_name(&self.identity)
            || self.machine.as_ref().is_some_and(|name| {
                !matches!(tool, Tool::Claude | Tool::Codex) || !files::valid_name(name)
            })
        {
            return Err(UNTRUSTED);
        }
        for other in [STORE, crate::herdr::STORE, crate::providers::STORE]
            .into_iter()
            .chain(Tool::ALL.map(|t| settings.storage_path(t)))
        {
            storage::check_overlap(&self.path, other)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Install,
    Trust,
    Disable,
    Sync,
    Approve,
    Adopt,
    Reapply,
    Relinquish,
    Rollback,
    Automatic,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: Action,
    tool: Tool,
    source: Option<Trust>,
    revision: Option<String>,
    confirm: bool,
}
fn base(env: &Environment, tool: Tool) -> PathBuf {
    env.path(RUN).join(tool.name())
}
fn lease(env: &Environment, install: bool) -> Result<StorageLease> {
    let parent = storage::parent(env, STORE)?;
    let exists = tools::entry_exists(&storage::anchor(&parent).join("ai-cli-manager-skillshare"))?;
    let store = StorageLease::open(env, STORE, !exists && install, true)?;
    let owner = store.root().join("owner");
    if !exists {
        environment::replace_bytes(&owner, b"ai-cli-manager-skillshare-v1")?;
    }
    if files::read(&owner, 64)?.as_deref() != Some("ai-cli-manager-skillshare-v1") {
        return Err(INVALID);
    }
    Ok(store)
}
fn configure(env: &Environment, tool: Tool, source: Option<Trust>) -> Result<()> {
    let _lock = jobs::lock_file(&env.path("/run/ai-cli-manager/settings.lock"))?;
    let mut settings = env.settings()?;
    settings.tool_mut(tool).skillshare = source;
    settings.validate()?;
    environment::write_json(
        &env.path("/boot/config/plugins/ai-cli-manager/settings.json"),
        &settings,
    )
}
fn lock(env: &Environment) -> Result<File> {
    jobs::lock_file(&env.path(RUN).join("worker.lock"))
}
pub(crate) fn shutdown(env: &Environment, until: Instant) -> Result<()> {
    while env.path(RUN).exists() {
        match lock(env) {
            Ok(_) => break,
            Err(e) if e.code() == "busy" && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
fn input() -> Result<Request> {
    let mut data = Vec::new();
    std::io::stdin()
        .take(4097)
        .read_to_end(&mut data)
        .context("cannot read Skillshare request")?;
    if data.len() > 4096 {
        return Err(INVALID);
    }
    let request: Request = serde_json::from_slice(&data)?;
    if !request.confirm
        || (request.action == Action::Trust) != request.source.is_some()
        || request.revision.is_some()
            != matches!(
                request.action,
                Action::Approve | Action::Adopt | Action::Reapply | Action::Relinquish
            )
        || request
            .revision
            .as_ref()
            .is_some_and(|r| r.len() != 64 || !r.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(UNTRUSTED);
    }
    Ok(request)
}
pub(crate) fn request(env: &Environment) -> Result<Value> {
    let req = input()?;
    if req.action == Action::Automatic {
        return Err(INVALID);
    }
    enqueue(env, &req)
}
fn enqueue(env: &Environment, request: &Request) -> Result<Value> {
    let _admission = jobs::lock_file(&env.path("/run/ai-cli-manager/admission.lock"))?;
    if env.stopping() {
        return Err(STOP);
    }
    let _available = lock(env)?;
    let mut child = Command::new(std::env::current_exe().context("cannot locate manager")?)
        .args(["__internal", "skillshare-worker", "--background"])
        .current_dir("/")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start Skillshare")?;
    let mut pipe = child.stdin.take().ok_or(INVALID)?;
    pipe.write_all(&serde_json::to_vec(request)?)
        .context("cannot queue Skillshare")?;
    drop(_available);
    drop(pipe);
    let mut ack = [0];
    child
        .stdout
        .take()
        .ok_or(INVALID)?
        .read_exact(&mut ack)
        .context("Skillshare worker did not start")?;
    if ack != [1] {
        return Err(INVALID);
    }
    Ok(json!({"enqueued":true}))
}

pub(crate) fn watchdog(env: &Environment) -> Result<()> {
    let settings = env.settings()?;
    let now = timestamp()?;
    let mut failure = None;
    for tool in Tool::ALL {
        let agent = settings.tool(tool);
        if !agent.enabled
            || !agent.initialized
            || agent.skillshare.as_ref().is_none_or(|s| s.manual)
            || !env.path(tool.marker()).is_file()
            || !storage::available(env, STORE)?
        {
            continue;
        }
        let report = match status(env, tool) {
            Ok(report) => report,
            Err(e) => {
                failure = Some(e);
                continue;
            }
        };
        if let Some(next) = report["next"].as_u64()
            && next > now
            && next <= now + 3600
        {
            continue;
        }
        if jobs::active(env, tool)? {
            continue;
        }
        return enqueue(
            env,
            &Request {
                tool,
                action: Action::Automatic,
                confirm: true,
                source: None,
                revision: None,
            },
        )
        .map(|_| ());
    }
    failure.map_or(Ok(()), Err)
}
pub(crate) fn status(env: &Environment, tool: Tool) -> Result<Value> {
    let path = base(env, tool).join("status.json");
    let mut report = match files::read(&path, 1 << 20)? {
        Some(text) => match serde_json::from_str::<Value>(&text) {
            Ok(value) if value.is_object() => value,
            // This boot-local report is derived. Recover it on the next check.
            _ => json!({"error":"invalid_skillshare_status"}),
        },
        None => json!({}),
    };
    report["target"] = json!(package::VERSION);
    let executable = env.path(format!(
        "/root/.ai-cli-manager/skillshare/skillshare-{}",
        package::VERSION
    ));
    report["version"] = if executable.is_file() {
        json!(package::VERSION)
    } else {
        Value::Null
    };
    report["busy"] = json!(
        match files::read(&env.path(RUN).join("worker.json"), 4096)? {
            Some(text) => process::alive(&serde_json::from_str(&text)?)?,
            None => false,
        }
    );
    Ok(report)
}

pub(crate) fn worker(env: &Environment, background: bool) -> Result<Value> {
    let req = input()?;
    let _guard = lock(env)?;
    if env.stopping() {
        return Err(STOP);
    }
    environment::write_json(
        &env.path(RUN).join("worker.json"),
        &process::identity(std::process::id())?,
    )?;
    if background {
        std::io::stdout()
            .write_all(&[1])
            .and_then(|_| std::io::stdout().flush())
            .context("cannot acknowledge Skillshare job")?;
    }
    let dir = base(env, req.tool);
    environment::private_directory(&dir)?;
    let mut report = status(env, req.tool)?;
    report["action"] = json!(req.action);
    report["revision"] = Value::Null;
    let mut worker = env.clone();
    worker.cancel_on_stop = true;
    let result = execute(&worker, &req, &mut report);
    let error = result.as_ref().err().map(ManagerError::code);
    report["error"] = json!(error);
    let now = timestamp()?;
    report["checked"] = json!(now);
    report["next"] = json!(
        now + match error {
            Some("busy" | "not_ready") => 15,
            Some("skillshare_conflict") | None => 3600,
            _ => 300,
        }
    );
    environment::write_json(&dir.join("status.json"), &report)?;
    if !env.stopping()
        && matches!(
            error,
            None | Some("skillshare_conflict" | "skillshare_trust")
        )
    {
        crate::diagnostics::skillshare(env, req.tool, error)?;
    }
    result.map(|_| json!({"done":true}))
}
fn execute(env: &Environment, req: &Request, report: &mut Value) -> Result<()> {
    let tool = req.tool;
    if req.action == Action::Disable {
        configure(env, tool, None)?;
        *report = json!({"action":"disable"});
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(35);
    let install = req.action == Action::Install;
    let store = lease(env, install)?;
    let settings = env.settings()?;
    let limits = settings.tool(tool);
    crate::operations::upstream::check_memory(env, limits, 128 << 20)?;
    if store.available_bytes()? < (u64::from(limits.storage_reserve_mib) << 20) + (128 << 20) {
        return Err(ManagerError::Rejected(
            "insufficient_capacity",
            "reserve 128 MiB for Skillshare beyond the storage reserve",
        ));
    }
    let binary = package::ensure(env, &store, install, deadline)?;
    report["version"] = json!(package::VERSION);
    if install {
        return Ok(());
    }
    let selected = settings.tool(tool);
    if !selected.enabled || !selected.initialized || !env.path(tool.marker()).is_file() {
        return Err(ManagerError::Rejected(
            "not_ready",
            "initialize the agent first",
        ));
    }
    let source = req
        .source
        .as_ref()
        .or(selected.skillshare.as_ref())
        .ok_or(UNTRUSTED)?;
    source.validate(&settings, tool)?;
    if req.action == Action::Automatic && source.manual {
        return Err(UNTRUSTED);
    }
    let _tool = jobs::lock_file(&env.path(tool.lock()))?;
    if env.stopping() {
        return Err(STOP);
    }
    let latest = env.settings()?;
    if !latest.tool(tool).enabled || latest.tool(tool).skillshare != selected.skillshare {
        return Err(UNTRUSTED);
    }
    sync::run(env, req, source, &store, &binary, deadline, report)
}
