use super::*;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    owned: Files,
    previous: Option<Files>,
    ignored: BTreeSet<String>,
    transaction: Option<Change>,
    paused: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    before: Files,
    after: Files,
}
impl State {
    fn load(path: &Path) -> Result<Self> {
        let Some(text) = files::read(path, 64 << 20)? else {
            return Ok(Self::default());
        };
        let state: Self = serde_json::from_str(&text)?;
        files::validate(&state.owned)?;
        if let Some(set) = &state.previous {
            files::validate(set)?
        }
        if let Some(change) = &state.transaction {
            files::validate(&change.before)?;
            files::validate(&change.after)?;
        }
        Ok(state)
    }
    fn finish(
        &mut self,
        env: &Environment,
        tool: Tool,
        path: &Path,
        deadline: Instant,
    ) -> Result<()> {
        let Some(change) = self.transaction.as_ref() else {
            return Ok(());
        };
        if let Err(e) = apply(env, tool, change) {
            if matches!(e, ManagerError::Rollback { .. }) {
                return Err(e);
            }
            self.transaction = None;
            environment::replace_json(path, self)?;
            return Err(e);
        }
        if env.stopping() {
            return Err(STOP);
        }
        if let Err(error) = crate::generations::capture(env, tool, deadline) {
            let reverse = Change {
                before: change.after.clone(),
                after: change.before.clone(),
            };
            if let Err(rollback) = apply(env, tool, &reverse) {
                return Err(error.after_rollback(Err(rollback)));
            }
            self.transaction = None;
            environment::replace_json(path, self)?;
            return Err(error);
        }
        self.previous = Some(change.before.clone());
        self.owned = change.after.clone();
        self.transaction = None;
        environment::replace_json(path, self)
    }
}
fn keys<'a>(a: &'a Files, b: &'a Files) -> BTreeSet<&'a String> {
    a.keys().chain(b.keys()).collect()
}

fn apply(env: &Environment, tool: Tool, change: &Change) -> Result<()> {
    let mut done = Vec::new();
    for key in keys(&change.before, &change.after) {
        let before = change.before.get(key);
        let after = change.after.get(key);
        let result = (|| {
            if env.stopping() {
                return Err(STOP);
            }
            let current = files::live(env, tool, key)?;
            if current.as_ref() == after {
                return Ok(());
            }
            if current.as_ref() != before {
                return Err(CONFLICT);
            }
            write(env, tool, key, before, after)?;
            done.push(key);
            Ok(())
        })();
        if let Err(error) = result {
            for name in done.into_iter().rev() {
                if let Err(undo) = write(
                    env,
                    tool,
                    name,
                    change.after.get(name),
                    change.before.get(name),
                ) {
                    return Err(error.after_rollback(Err(undo)));
                }
            }
            return Err(error);
        }
    }
    Ok(())
}
fn write(
    env: &Environment,
    tool: Tool,
    key: &str,
    expected: Option<&String>,
    next: Option<&String>,
) -> Result<()> {
    let (_dir, path) = files::target(env, tool, key, next.is_some())?.ok_or(CONFLICT)?;
    if files::live(env, tool, key)?.as_ref() != expected {
        return Err(CONFLICT);
    }
    match next {
        Some(value) if expected.is_none() => {
            let mut staged = tempfile::NamedTempFile::new_in(path.parent().ok_or(INVALID)?)
                .context("cannot stage skill")?;
            staged
                .write_all(value.as_bytes())
                .context("cannot write skill")?;
            staged.persist_noclobber(&path).map_err(|_| CONFLICT)?;
        }
        Some(value) => environment::replace_bytes(&path, value.as_bytes())?,
        None => fs::remove_file(path).context("cannot retire owned file")?,
    }
    Ok(())
}

fn revision(
    env: &Environment,
    source: &Trust,
    tool: Tool,
    local: &Files,
    desired: &Files,
    owned: &Files,
    deadline: Instant,
) -> Result<String> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(env.path("/root")).context("cannot stage review")?;
    serde_json::to_writer(
        &mut tmp,
        &(package::VERSION, tool, source, local, desired, owned),
    )?;
    let out = process::run_checked(env, "sha256sum", &[tmp.path().as_os_str().into()], deadline)?;
    let hash = std::str::from_utf8(&out)
        .map_err(|_| INVALID)?
        .split_whitespace()
        .next()
        .ok_or(INVALID)?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    Ok(hash.into())
}

pub(super) fn run(
    env: &Environment,
    req: &Request,
    source: &Trust,
    store: &StorageLease,
    binary: &Path,
    deadline: Instant,
    report: &mut Value,
) -> Result<()> {
    let tool = req.tool;
    let path = store.root().join(format!("{}.json", tool.name()));
    let mut state = State::load(&path)?;
    state.finish(env, tool, &path, deadline)?;
    let rollback = req.action == Action::Rollback;
    let mut desired = if rollback {
        state.previous.clone().ok_or(INVALID)?
    } else {
        let snapshot = files::source(env, tool, source)?;
        files::stage(env, binary, &snapshot, deadline)?;
        if snapshot != files::source(env, tool, source)? {
            return Err(UNTRUSTED);
        }
        snapshot
    };
    desired.retain(|key, _| !state.ignored.contains(key));
    let mut local = Files::new();
    let mut conflicts = Vec::new();
    let mut changes = Vec::new();
    for key in keys(&state.owned, &desired) {
        let current = files::live(env, tool, key)?;
        if current.as_ref() != state.owned.get(key) {
            conflicts.push(key.clone());
        }
        if current.as_ref() != desired.get(key) {
            changes.push(key.clone());
        }
        if let Some(value) = current {
            local.insert(key.clone(), value);
        }
        files::validate(&local)?;
    }
    let token = revision(env, source, tool, &local, &desired, &state.owned, deadline)?;
    let approved = req.revision.as_deref() == Some(&token);
    if req.action == Action::Trust {
        // Trust authorizes reading this source. Local conflicts still require a separate decision.
        configure(env, tool, Some(source.clone()))?;
    }
    *report = json!({"action":req.action,"version":package::VERSION,"revision":token,"conflicts":conflicts,"changes":changes,"rollback":state.previous.is_some(),"paused":state.paused,"pending":false});
    if matches!(
        req.action,
        Action::Adopt | Action::Reapply | Action::Relinquish | Action::Approve
    ) && !approved
    {
        return Err(UNTRUSTED);
    }
    if req.action == Action::Relinquish {
        if conflicts.is_empty() {
            return Err(INVALID);
        }
        crate::generations::capture(env, tool, deadline)?;
        for key in conflicts {
            state.owned.remove(&key);
            if let Some(prev) = &mut state.previous {
                prev.remove(&key);
            }
            state.ignored.insert(key);
        }
        report["conflicts"] = json!([]);
        return environment::replace_json(&path, &state);
    }
    if req.action == Action::Adopt {
        if conflicts.is_empty() {
            return Err(INVALID);
        }
        crate::generations::capture(env, tool, deadline)?;
        state.owned = local;
        state.paused = true;
        report["paused"] = json!(true);
        report["conflicts"] = json!([]);
        return environment::replace_json(&path, &state);
    }
    if !conflicts.is_empty() && req.action != Action::Reapply {
        return Err(CONFLICT);
    }
    if !rollback
        && (source.strict || state.paused || state.owned.keys().any(|k| !desired.contains_key(k)))
        && !approved
        && desired != state.owned
    {
        report["pending"] = json!(true);
        return Ok(());
    }
    if rollback {
        state.paused = true
    }
    if req.action == Action::Approve && !source.strict {
        state.paused = false;
    }
    if local != desired || state.owned != desired {
        if env.stopping() {
            return Err(STOP);
        }
        state.transaction = Some(Change {
            before: local,
            after: desired,
        });
        environment::replace_json(&path, &state)?;
        state.finish(env, tool, &path, deadline)?;
    }
    report["changes"] = json!([]);
    report["conflicts"] = json!([]);
    report["paused"] = json!(state.paused);
    report["rollback"] = json!(state.previous.is_some());
    Ok(())
}
