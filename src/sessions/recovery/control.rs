use super::*;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Create {
        tool: Tool,
        #[serde(default)]
        restricted: bool,
        cwd: String,
        model: Option<String>,
        effort: Option<String>,
        confirm: bool,
    },
    Organize {
        tool: Tool,
        id: String,
        name: Option<String>,
        group: Option<String>,
    },
    Resume {
        tool: Tool,
        #[serde(default)]
        restricted: bool,
        id: String,
        confirm: bool,
    },
    Retry {
        tool: Tool,
        #[serde(default)]
        restricted: bool,
        id: String,
        confirm: bool,
    },
    Stop {
        tool: Tool,
        id: String,
        instance: String,
        confirm: bool,
    },
    Remap {
        tool: Tool,
        id: String,
        cwd: String,
        confirm: bool,
    },
    Dismiss {
        tool: Tool,
        id: String,
        confirm: bool,
    },
}
const NOT_READY: ManagerError = ManagerError::Rejected(
    "session_not_ready",
    "check agent readiness, permissions, root consent and Herdr Core",
);
const NOT_OWNED: ManagerError = ManagerError::Rejected(
    "session_not_owned",
    "refresh sessions and verify this terminal in Herdr",
);

pub(crate) fn request(env: &Environment) -> Result<Value> {
    let mut input = Vec::new();
    io::stdin()
        .take(16385)
        .read_to_end(&mut input)
        .context("cannot read session request")?;
    if input.len() > 16384 || env.stopping() {
        return Err(INVALID_RECORD);
    }
    match serde_json::from_slice::<Request>(&input)? {
        Request::Create {
            tool,
            restricted,
            cwd,
            model,
            effort,
            confirm: true,
        } => create(
            env,
            tool,
            cwd,
            Preferences {
                model,
                effort,
                restricted,
            },
        ),
        Request::Organize {
            tool,
            id,
            name,
            group,
        } => {
            if name.as_deref().is_some_and(|s| !evidence::title(s))
                || group.as_deref().is_some_and(|s| !evidence::title(s))
            {
                return Err(INVALID_RECORD);
            }
            let mut reg = Registry::open(env, tool)?;
            if reg.storage.is_none() {
                return Err(WAIT);
            }
            let e = reg.data.records.get_mut(&id).ok_or(INVALID_RECORD)?;
            e.alias = name;
            e.group = group;
            reg.data.version = 2;
            reg.save()?;
            Ok(json!({"saved":true}))
        }
        Request::Stop {
            tool,
            id,
            instance,
            confirm: true,
        } => stop(env, tool, &id, &instance),
        Request::Resume {
            tool,
            restricted,
            id,
            confirm: true,
        } => resume(env, tool, &id, false, restricted),
        Request::Retry {
            tool,
            restricted,
            id,
            confirm: true,
        } => resume(env, tool, &id, true, restricted),
        Request::Remap {
            tool,
            id,
            cwd,
            confirm: true,
        } => decide(env, tool, &id, Decision::Remap, Some(cwd), true),
        Request::Dismiss {
            tool,
            id,
            confirm: true,
        } => decide(env, tool, &id, Decision::Dismiss, None, true),
        _ => Err(INVALID_RECORD),
    }
}
fn ready(env: &Environment, tool: Tool) -> Result<ProcessIdentity> {
    let settings = env.settings()?;
    let status = crate::operations::status(env, ToolSelection::All)?;
    let report = &status["tools"][tool.name()];
    if status["herdr"]["ready"] != true
        || report["accepting_sessions"] != true
        || report["session_warning"] != false
        || report["session_recovered"] != false
        || (tool.requires_manual_launch_consent() && !settings.tool(tool).allow_root_recovery)
        || jobs::active(env, tool)?
        || env.stopping()
    {
        return Err(NOT_READY);
    }
    tools::inspect_live(env, tool)?;
    herdr::running(env)?.ok_or(NOT_READY)
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    #[serde(default)]
    restricted: bool,
    owner: ProcessIdentity,
    boot: String,
    cwd: String,
    terminal: String,
    address: String,
}
fn receipt(env: &Environment, tool: Tool) -> PathBuf {
    path(env, tool).join("launch.json")
}
fn pending(env: &Environment, tool: Tool) -> Result<Option<Launch>> {
    let Some(bytes) = crate::configuration::read_optional(&receipt(env, tool))? else {
        return Ok(None);
    };
    let launch: Launch = serde_json::from_slice(&bytes)?;
    if launch.boot == boot()? && process::alive(&launch.owner)? {
        Ok(Some(launch))
    } else {
        Ok(None)
    }
}
pub(super) fn bind(env: &Environment, tool: Tool, entry: &mut Entry) -> Result<()> {
    if let Some(launch) = pending(env, tool)?
        && Some(&launch.owner) == entry.owner.as_ref()
        && entry.cwd == launch.cwd
    {
        // A CLI may rewrite its process title before sending SessionStart.
        entry.preferences.restricted |= launch.restricted;
        entry.terminal = Some(launch.terminal);
        entry.address = Some(launch.address);
        fs::remove_file(receipt(env, tool)).context("cannot retire session receipt")?;
    }
    Ok(())
}
fn create(env: &Environment, tool: Tool, cwd: String, prefs: Preferences) -> Result<Value> {
    if !valid("new", &cwd)
        || !prefs.valid(tool)
        || (tool == Tool::Opencode && prefs.model.is_some())
    {
        return Err(INVALID_RECORD);
    }
    let project = evidence::project(env, &cwd)?.ok_or(INVALID_RECORD)?;
    let _service = herdr::service_lock(env)?;
    let _tool = jobs::lock_file(&env.path(tool.lock()))?;
    let server = ready(env, tool)?;
    // Hold the journal until the returned PID is recorded, even if SessionStart fires immediately.
    let reg = Registry::until(env, tool, Instant::now())?;
    if reg.storage.is_none()
        || pending(env, tool)?.is_some()
        || !evidence::permitted(env, tool, &cwd, prefs.restricted)?
    {
        return Err(NOT_READY);
    }
    let mut argv = vec![env.path(tool.launcher()).to_string_lossy().into_owned()];
    prefs.append_managed(tool, &mut argv)?;
    let name = terminal_name()?;
    let params = json!({"argv":argv,"cwd":env.path(&cwd),"name":name,"labels":{"aim":name},"bg":true,"keep":false,"no_notify":true});
    let _admission = jobs::lock_file(&env.path("/run/ai-cli-manager/admission.lock"))?;
    if env.stopping() || evidence::project(env, &cwd)? != Some(project) {
        return Err(INVALID_RECORD);
    }
    let (owner, address) = reconcile::launch(env, &server, params, &name)?;
    environment::write_json(
        &receipt(env, tool),
        &Launch {
            restricted: prefs.restricted,
            owner,
            boot: boot()?,
            cwd,
            terminal: name.clone(),
            address,
        },
    )?;
    Ok(json!({"started":true,"terminal":name}))
}

fn resume(env: &Environment, tool: Tool, id: &str, retry: bool, restricted: bool) -> Result<Value> {
    let _service = herdr::service_lock(env)?;
    let _tool = jobs::lock_file(&env.path(tool.lock()))?;
    let server = ready(env, tool)?;
    let rows = reconcile::terminals(env, &server, deadline())?;
    let mut reg = Registry::until(env, tool, Instant::now())?;
    let entry = reg.data.records.get_mut(id).ok_or(INVALID_RECORD)?;
    // A failed preflight leaves this change in memory only. A successful claim
    // journals the profile before launch and subsequent retries cannot drop it.
    entry.preferences.restricted |= restricted;
    if !entry.preferences.valid(tool) {
        return Err(INVALID_RECORD);
    }
    if !(if retry {
        matches!(entry.intent, Intent::Review | Intent::Pending)
    } else {
        entry.intent == Intent::Closed
    }) || (entry.boot == boot()?
        && entry
            .owner
            .as_ref()
            .is_some_and(|p| process::alive(p).unwrap_or(true)))
        || pending(env, tool)?.is_some()
    {
        return Err(INVALID_RECORD);
    }
    if !reconcile::claim(env, &mut reg, id, &server, &rows, timestamp()?, true)? {
        return Err(INVALID_RECORD);
    }
    Ok(json!({"started":true}))
}
pub(super) fn instance(e: &Entry) -> Option<String> {
    let owner = e.owner.as_ref()?;
    Some(format!(
        "{}-{}-{}-{}",
        e.boot,
        owner.identifier,
        owner.start_ticks,
        e.address.as_deref()?
    ))
}
fn stop(env: &Environment, tool: Tool, id: &str, token: &str) -> Result<Value> {
    let _service = herdr::service_lock(env)?;
    let _tool = jobs::lock_file(&env.path(tool.lock()))?;
    let server = herdr::running(env)?.ok_or(NOT_READY)?;
    let mut reg = Registry::until(env, tool, Instant::now())?;
    if reg.storage.is_none() {
        return Err(WAIT);
    }
    let e = reg.data.records.get_mut(id).ok_or(NOT_OWNED)?;
    if instance(e).as_deref() != Some(token) || e.boot != boot()? || e.intent != Intent::Active {
        return Err(NOT_OWNED);
    }
    let address = e.address.clone().ok_or(NOT_OWNED)?;
    let original = e.clone();
    let _admission = jobs::lock_file(&env.path("/run/ai-cli-manager/admission.lock"))?;
    let verify = || -> Result<()> {
        let rows = reconcile::terminals(env, &server, deadline())?;
        if env.stopping()
            || !rows
                .iter()
                .any(|r| r["state"] == "live" && reconcile::owned(&original, r))
            || !process::alive(original.owner.as_ref().ok_or(NOT_OWNED)?)?
        {
            return Err(NOT_OWNED);
        }
        Ok(())
    };
    verify()?;
    e.intent = Intent::Closed;
    let stopped_at = timestamp()?;
    e.since = stopped_at;
    reg.save()?;
    let result = verify().and_then(|_| {
        herdr::call(
            env,
            &server,
            "terminal.kill",
            json!({"terminal":address}),
            deadline(),
        )
    });
    if !matches!(result,Ok(ref row) if row["state"]=="finished") {
        reg.data.records.get_mut(id).ok_or(INVALID_RECORD)?.intent = Intent::Review;
        reg.save()?;
        return Err(NOT_OWNED);
    }
    // Core confirmed exit. Keep the closure after journal retention expires,
    // even if the client never delivered SessionEnd.
    let _index_lock = lock(env, tool)?;
    let days = env.settings()?.closed_session_days;
    let mut index = read(env, tool, days, stopped_at)?;
    if let Some(position) = index.sessions.iter().position(|session| {
        session.session_id == id
            && session.boot == original.boot
            && session.owner == original.owner
            && session.last_activity <= stopped_at
    }) {
        let mut closed = index.sessions.remove(position);
        if days > 0 {
            closed.state = State::Closed;
            closed.last_activity = stopped_at;
            index.sessions.insert(0, closed);
        }
        write_index(env, tool, &index)?;
    }
    Ok(json!({"stopped":true}))
}

pub(super) fn terminal_name() -> Result<String> {
    let mut random = [0u8; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut random))
        .context("cannot reserve terminal name")?;
    Ok(format!("aim-{:028x}", u128::from_le_bytes(random) >> 16))
}
