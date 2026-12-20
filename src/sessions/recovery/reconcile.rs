use super::*;

pub(super) fn terminals(
    env: &Environment,
    server: &ProcessIdentity,
    deadline: Instant,
) -> Result<Vec<Value>> {
    let mut report = herdr::call(env, server, "terminal.list", json!({"all":true}), deadline)?;
    serde_json::from_value(report["terminals"].take()).map_err(|_| INVALID_RECORD)
}

pub(super) fn owned(e: &Entry, row: &Value) -> bool {
    e.address.as_deref().is_some_and(|a| row["address"] == a)
        && e.terminal
            .as_deref()
            .is_some_and(|n| row["name"] == n && row["labels"]["aim"] == n)
        && e.owner.as_ref().is_some_and(|p| row["pid"] == p.identifier)
}

fn resume(env: &Environment, tool: Tool, id: &str, e: &Entry) -> Result<Vec<String>> {
    let target = if tool == Tool::Pi {
        if e.cwd != e.original {
            return Err(INVALID_RECORD);
        }
        evidence::transcript_file(
            &env.path("/root").join(tool.persistence().state),
            tool,
            id,
            &e.original,
        )?
        .ok_or(INVALID_RECORD)?
        .into_os_string()
        .into_string()
        .map_err(|_| INVALID_RECORD)?
    } else {
        id.to_owned()
    };
    let mut args = vec![
        env.path(tool.launcher()).to_string_lossy().into_owned(),
        tool.resume_flag().into(),
        target,
    ];
    e.preferences.append_managed(tool, &mut args)?;
    Ok(args)
}

fn crash(e: &mut Entry, now: u64) {
    if now.saturating_sub(e.since) >= 900 {
        e.attempts = 0
    }
    if let Some(delay) = [10, 30, 90].get(e.attempts as usize) {
        e.next = now + delay;
        e.attempts += 1;
        e.intent = Intent::Pending;
    } else {
        e.intent = Intent::Review
    }
}

fn reconcile(e: &mut Entry, rows: &[Value], boot: &str, now: u64, capture: bool) -> Result<()> {
    if !matches!(e.intent, Intent::Claimed | Intent::Active | Intent::Pending) {
        return Ok(());
    }
    let same = e.boot == boot;
    let alive = same
        && match &e.owner {
            Some(p) => process::alive(p)?,
            None => false,
        };
    if alive
        && let Some(row) = rows.iter().find(|r| {
            r["state"] == "live" && e.owner.as_ref().is_some_and(|p| r["pid"] == p.identifier)
        })
    {
        if e.address.is_none()
            && let Some(name) = row["name"].as_str().filter(|v| evidence::label(v))
        {
            e.terminal = Some(name.to_owned())
        }
        if let Some(title) = row["title"].as_str().filter(|v| evidence::title(v)) {
            e.title = Some(title.to_owned())
        }
    }
    let row = rows.iter().find(|r| owned(e, r));
    if e.intent == Intent::Claimed {
        if !alive
            || now.saturating_sub(e.since) >= 90
            || capture
            || row.is_none_or(|r| {
                r["state"] != "live"
                    || matches!(r["status"]["state"].as_str(), Some("blocked" | "error"))
            })
        {
            e.intent = Intent::Review;
        } else if e.acknowledged && row.is_some_and(|r| r["status"]["state"] == "idle") {
            e.intent = Intent::Active;
            e.since = now;
        }
    } else if alive {
        if e.address.is_some() && row.is_none_or(|r| r["state"] != "live") {
            e.intent = Intent::Review;
        } else if capture {
            e.intent = Intent::Pending;
            e.next = 0
        } else {
            e.intent = Intent::Active;
        }
    } else if e.intent == Intent::Active {
        if !same {
            e.intent = Intent::Pending;
            e.next = 0;
        } else if row.is_some_and(|r| {
            r["state"] == "finished" && matches!(r["signal"].as_i64(), Some(4 | 6 | 7 | 8 | 11))
        }) {
            crash(e, now)
        } else {
            e.intent = Intent::Review;
        }
    }
    Ok(())
}

fn untracked(env: &Environment, tool: Tool, id: &str, boot: &str, reg: &Registry) -> Result<bool> {
    Ok(tools::running_processes(env, tool)?.iter().any(|(p, exe)| {
        if crate::operations::daemon_manifest(env, tool, exe).is_some() {
            return false;
        }
        !reg.data.records.iter().any(|(other, x)| {
            other != id
                && x.boot == boot
                && x.owner.as_ref() == Some(p)
                && matches!(x.intent, Intent::Active | Intent::Claimed)
        })
    }))
}

pub(super) fn launch(
    env: &Environment,
    server: &ProcessIdentity,
    params: Value,
    terminal: &str,
) -> Result<(ProcessIdentity, String)> {
    let row = herdr::call(
        env,
        server,
        "terminal.run",
        params.clone(),
        Instant::now() + Duration::from_secs(2),
    )?;
    let address = row["address"]
        .as_str()
        .filter(|s| evidence::address(s))
        .ok_or(INVALID_RECORD)?;
    let pid = row["pid"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(INVALID_RECORD)?;
    if row["argv"] != params["argv"]
        || row["cwd"] != params["cwd"]
        || row["name"] != terminal
        || row["labels"]["aim"] != terminal
        || row["state"] != "live"
    {
        return Err(INVALID_RECORD);
    }
    Ok((process::identity(pid)?, address.to_owned()))
}
pub(super) fn claim(
    env: &Environment,
    reg: &mut Registry,
    id: &str,
    server: &ProcessIdentity,
    rows: &[Value],
    now: u64,
    explicit: bool,
) -> Result<bool> {
    let tool = reg.data.tool;
    let e = &reg.data.records[id];
    let project = evidence::project(env, &e.cwd);
    if matches!(project, Ok(None)) {
        if explicit {
            return Ok(false);
        }
        let entry = reg.data.records.get_mut(id).ok_or(INVALID_RECORD)?;
        entry.delay = (entry.delay * 2).clamp(5, 300);
        entry.next = now + entry.delay;
        reg.save()?;
        return Ok(false);
    }
    let terminal = match &e.terminal {
        Some(name) => name.clone(),
        None => control::terminal_name()?,
    };
    let collision = rows.iter().any(|r| {
        r["state"] == "live"
            && (r["name"] == terminal
                || r["argv"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|arg| arg == id)))
    });
    let current_boot = boot()?;
    if untracked(env, tool, id, &current_boot, reg)? {
        if explicit {
            return Err(ManagerError::Rejected(
                "untracked_agent",
                "check for an untracked process of this agent before retrying",
            ));
        }
        return Ok(false);
    }
    let lease = reg.storage.as_ref().ok_or(WAIT)?;
    if collision
        || !evidence::label(&terminal)
        || !matches!(project,Ok(Some((inode,ref mount))) if inode==e.inode && mount==&e.mount)
        || !matches!(
            evidence::verified(env, lease, tool, id, e, explicit),
            Ok(true)
        )
    {
        if explicit {
            return Ok(false);
        }
        reg.data.records.get_mut(id).ok_or(INVALID_RECORD)?.intent = Intent::Review;
        reg.save()?;
        return Ok(false);
    }
    let cwd = env.path(&e.cwd);
    let project = Path::new(&e.cwd)
        .file_name()
        .and_then(|p| p.to_str())
        .filter(|p| evidence::label(p))
        .unwrap_or("project");
    let mut params = json!({"argv":resume(env,tool,id,e)?,"cwd":cwd,"name":terminal,"labels":{"aim":terminal,"project":project},"bg":true,"keep":false,"no_notify":true});
    // Settings saves take this same lock. A revoked opt-in must leave the
    // pending entry unclaimed, even if evidence checks began before the save.
    let _admission = jobs::lock_file(&env.path("/run/ai-cli-manager/admission.lock"))?;
    let settings = env.settings()?;
    let agent = settings.tool(tool);
    if !settings.herdr_enabled
        || !agent.enabled
        || !agent.initialized
        || env.stopping()
        || ((!explicit || tool.requires_manual_launch_consent()) && !agent.allow_root_recovery)
    {
        return Ok(false);
    }
    let e = reg.data.records.get_mut(id).ok_or(INVALID_RECORD)?;
    if let Some(title) = &e.title {
        params["labels"]["title"] = json!(title);
    }
    e.intent = Intent::Claimed;
    e.owner = None;
    e.address = None;
    e.terminal = Some(terminal.clone());
    e.since = now;
    e.boot = boot()?;
    e.acknowledged = false;
    e.next = 0;
    e.delay = 0;
    reg.save()?;
    if env.stopping()
        || untracked(env, tool, id, &current_boot, reg)?
        || evidence::project(env, &reg.data.records[id].cwd)?
            != Some((
                reg.data.records[id].inode,
                reg.data.records[id].mount.clone(),
            ))
    {
        return Err(INVALID_RECORD);
    }
    let (owner, address) = launch(env, server, params, &terminal)?;
    let e = reg.data.records.get_mut(id).ok_or(INVALID_RECORD)?;
    e.owner = Some(owner);
    e.address = Some(address);
    reg.save()?;
    Ok(true)
}

pub(crate) fn tick(env: &Environment) -> Result<()> {
    let mut summary = crate::diagnostics::RecoverySummary::default();
    let outcome = advance(env, &mut summary);
    if env.stopping() {
        return outcome;
    }
    let delivery = (|| summary.flush(env, &env.settings()?.diagnostics, timestamp()?))();
    outcome.and(delivery)
}
fn advance(env: &Environment, summary: &mut crate::diagnostics::RecoverySummary) -> Result<()> {
    if env.stopping() {
        return Ok(());
    }
    let settings = env.settings()?;
    let _service = herdr::service_lock(env)?;
    let server = if settings.herdr_enabled {
        herdr::running(env)?
    } else {
        None
    };
    let now = timestamp()?;
    let boot = boot()?;
    let mut count = 0;
    let mut last = 0;
    let mut candidates = Vec::new();
    let mut rows = None;
    let mut blocked = false;
    for tool in Tool::ALL {
        let setting = settings.tool(tool);
        if !setting.enabled || !setting.initialized || !env.path(tool.marker()).is_file() {
            continue;
        }
        let mut reg = Registry::until(env, tool, Instant::now())?;
        if reg.storage.is_none() {
            blocked |= !reg.data.records.is_empty();
            for entry in reg
                .data
                .records
                .values()
                .filter(|e| e.intent == Intent::Claimed)
            {
                count += 1;
                last = last.max(entry.since);
            }
            continue;
        }
        if reg.data.records.is_empty() {
            continue;
        }
        if rows.is_none()
            && let Some(server) = &server
        {
            rows = Some(terminals(
                env,
                server,
                Instant::now() + Duration::from_secs(1),
            )?)
        }
        let before = reg.data.clone();
        let retention = u64::from(settings.closed_session_days) * 86400;
        reg.data.records.retain(|_, entry| {
            !matches!(entry.intent, Intent::Closed | Intent::Dismissed)
                || now.saturating_sub(entry.since) < retention
                || entry
                    .owner
                    .as_ref()
                    .is_some_and(|p| entry.boot == boot && process::alive(p).unwrap_or(true))
        });
        for (id, e) in &mut reg.data.records {
            reconcile(e, rows.as_deref().unwrap_or_default(), &boot, now, false)?;
            // Reconcile first so expired, blocked and mismatched claims
            // cannot use the standalone acknowledgement path.
            if tool == Tool::Codex
                && e.intent == Intent::Claimed
                && !e.acknowledged
                && rows.as_ref().is_some_and(|rows| {
                    rows.iter()
                        .any(|row| owned(e, row) && row["status"]["state"] == "idle")
                })
            {
                match codex::confirm_idle(env, id, e, now) {
                    Ok(true) => {
                        e.acknowledged = true;
                        e.intent = Intent::Active;
                        e.since = now;
                    }
                    Ok(false) => {}
                    Err(_) => e.intent = Intent::Review,
                }
            }
            if e.intent == Intent::Claimed {
                count += 1
            }
            if e.terminal.is_some() {
                last = last.max(e.since)
            }
            if e.intent == Intent::Pending && now >= e.next {
                candidates.push((tool, id.clone()))
            }
        }
        if before != reg.data
            || read_journal(&reg.base.join(FILE_NAME), tool)?.as_ref() != Some(&reg.data)
        {
            reg.save()?;
            for (id, e) in &reg.data.records {
                match (before.records[id].intent, e.intent) {
                    (Intent::Claimed, Intent::Active) => summary.resumed += 1,
                    (prior, Intent::Review) if prior != Intent::Review => summary.review += 1,
                    _ => {}
                }
            }
        }
    }
    let outcome = if blocked { Err(WAIT) } else { Ok(()) };
    let Some(server) = server else { return outcome };
    if candidates.is_empty() || count >= 2 || now.saturating_sub(last) < 3 {
        return outcome;
    }
    let status = crate::operations::status(env, ToolSelection::All)?;
    for (tool, id) in candidates {
        let report = &status["tools"][tool.name()];
        if !settings.tool(tool).allow_root_recovery {
            continue;
        }
        if report["accepting_sessions"] != true
            || report["session_warning"] != false
            || report["session_recovered"] != false
        {
            continue;
        }
        let Ok(_tool) = jobs::lock_file(&env.path(tool.lock())) else {
            continue;
        };
        let mut reg = Registry::until(env, tool, Instant::now())?;
        if reg
            .data
            .records
            .get(&id)
            .is_none_or(|e| e.intent != Intent::Pending)
        {
            continue;
        }
        if claim(
            env,
            &mut reg,
            &id,
            &server,
            rows.as_deref().unwrap_or_default(),
            now,
            false,
        )? {
            break;
        }
        if reg.data.records[&id].intent == Intent::Review {
            summary.review += 1;
        }
    }
    outcome
}

pub(crate) fn shutdown(env: &Environment, capture: Instant, drain: Instant) -> Result<()> {
    let _service = loop {
        match herdr::service_lock(env) {
            Err(error) if error.code() == "busy" && Instant::now() < capture => {
                std::thread::sleep(Duration::from_millis(10))
            }
            result => break result?,
        }
    };
    let settings = env.settings()?;
    let server = herdr::running(env)?;
    let boot = boot()?;
    let mut owned_addresses = Vec::new();
    let mut rows = Vec::new();
    if let Some(server) = &server {
        rows = terminals(env, server, capture)?
    }
    let mut failure = None;
    for tool in Tool::ALL {
        if !settings.tool(tool).initialized
            || !settings.tool(tool).enabled
            || !env.path(tool.marker()).is_file()
        {
            continue;
        }
        if Instant::now() >= capture {
            failure = Some(ManagerError::Rejected(
                "capture_timeout",
                "session capture exceeded its deadline",
            ));
            break;
        }
        let capture_tool = (|| -> Result<()> {
            let mut reg = Registry::until(env, tool, capture)?;
            if reg.data.records.is_empty() {
                return Ok(());
            }
            let mut addresses = Vec::new();
            for e in reg.data.records.values_mut() {
                reconcile(e, &rows, &boot, timestamp()?, true)?;
                if e.intent == Intent::Pending
                    && e.boot == boot
                    && e.owner
                        .as_ref()
                        .is_some_and(|p| process::alive(p).unwrap_or(false))
                    && let Some(row) = rows.iter().find(|r| owned(e, r) && r["state"] == "live")
                {
                    addresses.push(row["address"].clone());
                }
            }
            reg.save()?;
            owned_addresses.extend(addresses);
            Ok(())
        })();
        if let Err(error) = capture_tool {
            failure = Some(error);
        }
    }

    if let Some(server) = &server {
        for address in owned_addresses {
            if Instant::now() >= drain {
                return Err(ManagerError::Rejected(
                    "drain_timeout",
                    "owned terminal drain exceeded its deadline",
                ));
            }
            match herdr::call(
                env,
                server,
                "terminal.kill",
                json!({"terminal":address}),
                drain.min(Instant::now() + Duration::from_secs(3)),
            ) {
                Ok(result) if result["state"] == "finished" => {}
                Ok(_) => failure = Some(INVALID_RECORD),
                Err(error) => failure = Some(error),
            }
        }
    }
    if let Some(error) = failure {
        return Err(error);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry() -> Entry {
        Entry {
            cwd: "/project space".into(),
            original: "/project space".into(),
            inode: 1,
            mount: "/".into(),
            boot: boot().unwrap(),
            owner: Some(process::identity(std::process::id()).unwrap()),
            intent: Intent::Active,
            since: 1,
            attempts: 0,
            delay: 0,
            next: 0,
            preferences: Default::default(),
            terminal: None,
            address: None,
            acknowledged: false,
            title: None,
            alias: None,
            group: None,
        }
    }
    #[test]
    fn disconnect_and_capture_do_not_terminate_independent_agents() {
        let mut e = entry();
        let boot = boot().unwrap();
        reconcile(&mut e, &[], &boot, 10, false).unwrap();
        assert_eq!(e.intent, Intent::Active);
        reconcile(&mut e, &[], &boot, 11, true).unwrap();
        assert_eq!(e.intent, Intent::Pending);
        reconcile(&mut e, &[], &boot, 12, false).unwrap();
        assert_eq!(e.intent, Intent::Active);
        assert!(process::alive(e.owner.as_ref().unwrap()).unwrap());
        e.owner = None;
        reconcile(&mut e, &[], &boot, 13, false).unwrap();
        assert_eq!(e.intent, Intent::Review);
    }
    #[test]
    fn only_interrupted_active_sessions_cross_boot() {
        for state in [
            Intent::Active,
            Intent::Closed,
            Intent::Review,
            Intent::Dismissed,
            Intent::Claimed,
        ] {
            let mut e = entry();
            e.intent = state;
            reconcile(&mut e, &[], "different", 100, false).unwrap();
            assert_eq!(
                e.intent,
                match state {
                    Intent::Active => Intent::Pending,
                    Intent::Claimed => Intent::Review,
                    _ => state,
                }
            );
        }
    }
    #[test]
    fn idle_requires_acknowledgement_matching_terminal_and_fresh_claim() {
        let boot = boot().unwrap();
        let mut e = entry();
        e.intent = Intent::Claimed;
        e.terminal = Some("lab".into());
        e.address = Some("t1".into());
        let row = json!({"name":"lab","address":"t1","labels":{"aim":"lab"},"state":"live","pid":std::process::id(),"status":{"state":"idle"}});
        reconcile(&mut e, std::slice::from_ref(&row), &boot, 5, false).unwrap();
        assert_eq!(e.intent, Intent::Claimed);
        e.acknowledged = true;
        let mut late = e.clone();
        reconcile(&mut late, std::slice::from_ref(&row), &boot, 91, false).unwrap();
        assert_eq!(late.intent, Intent::Review);
        let mut missing = e.clone();
        reconcile(&mut missing, &[], &boot, 6, false).unwrap();
        assert_eq!(missing.intent, Intent::Review);
        reconcile(&mut e, &[row], &boot, 6, false).unwrap();
        assert_eq!(e.intent, Intent::Active);
    }
    #[test]
    fn crash_schedule_exhausts_and_resets_after_healthy_period() {
        let mut e = entry();
        for delay in [10, 30, 90] {
            crash(&mut e, 10);
            assert_eq!(e.next, 10 + delay);
        }
        crash(&mut e, 11);
        assert_eq!(e.intent, Intent::Review);
        crash(&mut e, 901);
        assert_eq!(e.next, 911);
    }
}
