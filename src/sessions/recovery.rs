use super::*;
use crate::{domain::ToolSelection, environment, generations::StorageLease, herdr, tools};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;

pub(super) mod codex;
mod control;
pub(crate) use control::request;
mod evidence;
pub(super) use evidence::restricted_args;
mod reconcile;
pub(crate) use reconcile::{shutdown, tick};

const INVALID_RECORD: ManagerError = ManagerError::Rejected(
    "recovery_review",
    "inspect session recovery evidence before continuing",
);
const WAIT: ManagerError =
    ManagerError::Rejected("recovery_wait", "waiting for private agent storage");
const FILE_NAME: &str = "session-recovery.json";

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Intent {
    Active,
    Pending,
    Claimed,
    Review,
    Closed,
    Dismissed,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Preferences {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    restricted: bool,
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Entry {
    cwd: String,
    original: String,
    inode: u64,
    mount: String,
    boot: String,
    owner: Option<ProcessIdentity>,
    intent: Intent,
    since: u64,
    attempts: u8,
    delay: u64,
    next: u64,
    preferences: Preferences,
    terminal: Option<String>,
    address: Option<String>,
    acknowledged: bool,
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<String>,
}
type Records = BTreeMap<String, Entry>;
#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    tool: Tool,
    records: Records,
}

pub(crate) fn storage_lock(env: &Environment, tool: Tool) -> Result<fs::File> {
    let base = path(env, tool);
    let lock = jobs::lock_file(&base.join("lock"))?;
    if base.join("dirty.json").exists() {
        return Err(WAIT);
    }
    Ok(lock)
}

fn path(env: &Environment, tool: Tool) -> PathBuf {
    env.path(format!("/run/ai-cli-manager/{}-recovery", tool.name()))
}
fn read_journal(file: &Path, tool: Tool) -> Result<Option<Journal>> {
    if !tools::entry_exists(file)? {
        return Ok(None);
    }
    let handle = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(file)
        .context("cannot open recovery journal")?;
    let meta = handle
        .metadata()
        .context("cannot inspect recovery journal")?;
    if !meta.is_file()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
        || meta.nlink() != 1
        || meta.len() > LIMIT
    {
        return Err(INVALID_RECORD);
    }
    let journal: Journal = serde_json::from_reader(handle.take(LIMIT + 1))?;
    if !matches!(journal.version, 1 | 2)
        || journal.tool != tool
        || journal.records.iter().any(|(id, e)| {
            !valid(id, &e.cwd)
                || !valid(id, &e.original)
                || e.boot.len() != 36
                || e.attempts > 3
                || e.delay > 300
                || !e.preferences.valid(tool)
                || e.terminal.as_ref().is_some_and(|t| !evidence::label(t))
                || e.address.as_ref().is_some_and(|t| !evidence::address(t))
                || [&e.alias, &e.group]
                    .into_iter()
                    .flatten()
                    .any(|t| !evidence::title(t))
                || e.title.as_ref().is_some_and(|t| !evidence::title(t))
        })
    {
        return Err(INVALID_RECORD);
    }
    Ok(Some(journal))
}

struct Registry {
    _guard: fs::File,
    base: PathBuf,
    storage: Option<StorageLease>,
    data: Journal,
}
impl Registry {
    fn open(env: &Environment, tool: Tool) -> Result<Self> {
        Self::until(env, tool, Instant::now() + Duration::from_secs(5))
    }
    fn until(env: &Environment, tool: Tool, deadline: Instant) -> Result<Self> {
        let base = path(env, tool);
        environment::private_directory(&base)?;
        let guard = loop {
            match jobs::lock_file(&base.join("lock")) {
                Err(error) if error.code() == "busy" && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                result => break result?,
            }
        };
        let settings = env.settings()?;
        let store = settings.storage_path(tool);
        let storage =
            if crate::storage::available(env, store)? && tools::entry_exists(&env.path(store))? {
                Some(StorageLease::acquire(env, tool, false)?)
            } else {
                None
            };
        let mut data = match &storage {
            Some(lease) => read_journal(&lease.root().join(FILE_NAME), tool)?,
            None => None,
        }
        .unwrap_or(Journal {
            version: 2,
            tool,
            records: Records::new(),
        });
        let dirty = base.join("dirty.json");
        if let Some(local) = read_journal(&dirty, tool)? {
            data.records.extend(local.records);
        } else if storage.is_none()
            && let Some(local) = read_journal(&base.join(FILE_NAME), tool)?
        {
            data = local;
        }
        let registry = Self {
            _guard: guard,
            base,
            storage,
            data,
        };
        if registry.storage.is_some() && dirty.exists() {
            registry.save()?;
        }
        Ok(registry)
    }
    fn save(&self) -> Result<()> {
        let bytes = serde_json::to_vec(&self.data)?;
        if bytes.len() as u64 > LIMIT {
            return Err(INVALID_RECORD);
        }
        let dirty = self.base.join("dirty.json");
        environment::replace_bytes(&dirty, &bytes)?;
        environment::replace_bytes(&self.base.join(FILE_NAME), &bytes)?;
        let lease = self.storage.as_ref().ok_or(WAIT)?;
        environment::replace_bytes(&lease.root().join(FILE_NAME), &bytes)?;
        fs::remove_file(dirty).context("cannot clear pending recovery write")
    }
}

pub(super) fn conflict(env: &Environment, tool: Tool, id: &str) -> Result<()> {
    let mut registry = Registry::open(env, tool)?;
    if let Some(entry) = registry.data.records.get_mut(id) {
        entry.intent = Intent::Review;
        registry.save()?;
    }
    Ok(())
}

pub(super) fn observe(
    env: &Environment,
    tool: Tool,
    s: &Session,
    event: Event,
    conflicting: bool,
) -> Result<()> {
    let Some(owner) = &s.owner else {
        if path(env, tool).join(FILE_NAME).exists() {
            return conflict(env, tool, &s.session_id);
        }
        return Ok(());
    };
    let mut registry = Registry::open(env, tool)?;
    if env.stopping() {
        return Ok(());
    }
    let mut alias = None;
    let mut group = None;
    let previous = registry.data.records.get_mut(&s.session_id);
    if let Some(e) = previous {
        if e.intent == Intent::Dismissed
            || (e.intent == Intent::Closed && !matches!(event, Event::SessionStart))
        {
            return Ok(());
        }
        if conflicting
            || (e.boot == s.boot
                && e.owner
                    .as_ref()
                    .is_some_and(|p| p != owner && process::alive(p).unwrap_or(true)))
        {
            e.intent = Intent::Review;
        } else if matches!(event, Event::SessionEnd) {
            if e.owner.as_ref() != Some(owner) {
                return Ok(());
            }
            e.since = s.last_activity;
            e.intent = if s.state == State::Closed {
                Intent::Closed
            } else {
                Intent::Review
            };
        } else if e.intent == Intent::Claimed {
            if e.owner.as_ref() != Some(owner)
                || fs::read_link(format!("/proc/{}/cwd", owner.identifier)).ok()
                    != Some(env.path(&e.cwd))
                || e.cwd != s.cwd
                || e.boot != s.boot
                || s.last_activity.saturating_sub(e.since) > 90
            {
                e.intent = Intent::Review;
            } else if matches!(event, Event::SessionStart) {
                e.acknowledged = true;
            }
        } else if e.intent == Intent::Active && e.owner.as_ref() == Some(owner) && e.boot == s.boot
        {
            return Ok(());
        } else if e.intent != Intent::Closed || !matches!(event, Event::SessionStart) {
            e.intent = Intent::Review;
        } else {
            alias = e.alias.take();
            group = e.group.take();
            registry.data.records.remove(&s.session_id);
        }
        if registry.data.records.contains_key(&s.session_id) {
            return registry.save();
        }
    }
    if matches!(event, Event::SessionEnd) {
        return Ok(());
    }
    let Some(preferences) = evidence::interactive(tool, owner, &s.session_id)? else {
        return Ok(());
    };
    if fs::read_link(format!("/proc/{}/cwd", owner.identifier)).ok() != Some(env.path(&s.cwd)) {
        return Err(INVALID_RECORD);
    }
    let Some((inode, mount)) = evidence::project(env, &s.cwd)? else {
        return Ok(());
    };
    let intent = if conflicting || !matches!(event, Event::SessionStart) {
        Intent::Review
    } else {
        Intent::Active
    };
    registry.data.records.insert(
        s.session_id.clone(),
        Entry {
            cwd: s.cwd.clone(),
            original: s.cwd.clone(),
            inode,
            mount,
            boot: s.boot.clone(),
            owner: s.owner.clone(),
            intent,
            since: s.last_activity,
            attempts: 0,
            delay: 0,
            next: 0,
            preferences,
            terminal: None,
            address: None,
            acknowledged: false,
            title: None,
            alias,
            group,
        },
    );
    if !conflicting && matches!(event, Event::SessionStart) {
        control::bind(
            env,
            tool,
            registry
                .data
                .records
                .get_mut(&s.session_id)
                .ok_or(INVALID_RECORD)?,
        )?;
    }
    registry.save()
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Decision {
    Dismiss,
    Remap,
}

pub(crate) fn decide(
    env: &Environment,
    tool: Tool,
    id: &str,
    decision: Decision,
    cwd: Option<String>,
    confirmed: bool,
) -> Result<Value> {
    if matches!(decision, Decision::Remap) {
        herdr::require_ready(env, env.settings()?.herdr_enabled)?;
    }
    if !confirmed || env.stopping() {
        return Err(INVALID_RECORD);
    }
    let _lock = jobs::lock_file(&env.path(tool.lock()))?;
    let mut registry = Registry::open(env, tool)?;
    let entry = registry.data.records.get_mut(id).ok_or(INVALID_RECORD)?;
    match (decision, cwd) {
        (Decision::Dismiss, None) => {
            entry.intent = Intent::Dismissed;
            entry.since = timestamp()?;
        }
        (Decision::Remap, Some(cwd))
            if !tool.wrapped()
                && entry.intent == Intent::Pending
                && !(entry.boot == boot()?
                    && entry
                        .owner
                        .as_ref()
                        .is_some_and(|p| process::alive(p).unwrap_or(true)))
                && valid(id, &cwd) =>
        {
            let (inode, mount) = evidence::project(env, &cwd)?.ok_or(INVALID_RECORD)?;
            entry.inode = inode;
            entry.mount = mount;
            entry.cwd = cwd;
            entry.next = 0;
            entry.delay = 0;
        }
        _ => return Err(INVALID_RECORD),
    }
    registry.save()?;
    Ok(json!({"saved":true}))
}
pub(super) struct Summary {
    records: Records,
    pub(super) dirty: bool,
}

impl Summary {
    pub(super) fn stopped(&self, session: &Session) -> bool {
        self.records.get(&session.session_id).is_some_and(|entry| {
            entry.intent == Intent::Closed
                && entry.boot == session.boot
                && entry.owner.is_some()
                && entry.owner == session.owner
                && entry.since >= session.last_activity
        })
    }

    pub(super) fn record(&self, id: &str, boot: &str) -> Value {
        let Some(e) = self.records.get(id) else {
            return Value::Null;
        };
        let instance = if e.intent == Intent::Active
            && e.boot == boot
            && e.owner
                .as_ref()
                .is_some_and(|p| process::alive(p).unwrap_or(false))
        {
            control::instance(e)
        } else {
            None
        };
        json!({"instance":instance,"alias":e.alias,"group":e.group,"preferences":e.preferences,"attempts":e.attempts,"intent":e.intent,"project":e.cwd,"name":e.terminal,"title":e.title,"next":e.next})
    }
}

pub(super) fn summary(env: &Environment, tool: Tool) -> Result<Summary> {
    let base = path(env, tool);
    Ok(Summary {
        records: read_journal(&base.join(FILE_NAME), tool)?
            .map(|j| j.records)
            .unwrap_or_default(),
        dirty: base.join("dirty.json").exists(),
    })
}
